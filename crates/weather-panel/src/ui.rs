//! Native Win32 panel. The window thread renders state and owns the Windows
//! location session; local-index lookups and HTTP run on worker threads and
//! return through a channel polled by an 80 ms timer. The location session
//! stays on this thread because the first consent request must be issued by
//! the foreground window's UI thread. No request is ever issued from
//! `WM_PAINT`, `WM_CREATE` or a paint-adjacent message.
//!
//! Layout is a fixed 840 x 620 logical-pixel client area, scaled once per DPI.
//! Colours come from `GetSysColor`, so the panel follows the system palette
//! instead of baking a theme; the panel does not implement dark mode itself.

use crate::model::local_search;
use crate::{
    fmt_accuracy, parse_coordinates, FetchError, LoadState, Place, Reply, Request, SearchBatch,
    SearchKind, Session, Store,
};
use harbor_app_preferences::{
    effective_dpi_scale,
    runtime::{current_runtime_policy, preferences_changed_message, ThemeSurface},
    tr, Language, UiThemePalette,
};
use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::sync::mpsc::{self, Receiver, Sender};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.WeatherPanel.v2";
const TITLE: &str = "HarborDesk · 天气";
const POLL_TIMER: usize = 1;
const POLL_MS: u32 = 80;

// ID_SEARCH is IDOK so the dialog manager turns Enter in the edit into a click.
const ID_SEARCH: i32 = 1;
const ID_QUERY: i32 = 1001;
const ID_LIST: i32 = 1002;
const ID_USE: i32 = 1003;
const ID_REFRESH: i32 = 1004;
const ID_SYSTEM: i32 = 1005;
const ID_FORGET: i32 = 1006;
const ID_CURRENT: i32 = 1007;

const CLIENT_W: i32 = 840;
const CLIENT_H: i32 = 620;
const PAD: i32 = 24;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn theme_scale() -> u16 {
    THEME.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(ThemeSurface::interface_scale)
            .unwrap_or(100)
    })
}

fn theme_language() -> Language {
    THEME.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(ThemeSurface::language)
            .unwrap_or(Language::SimplifiedChinese)
    })
}

fn theme_palette() -> UiThemePalette {
    THEME.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(ThemeSurface::palette)
            .unwrap_or_else(|| {
                harbor_app_preferences::runtime::resolve_theme_palette(
                    harbor_app_preferences::Theme::System,
                )
            })
    })
}

fn poll_interval_ms() -> u32 {
    THEME.with(|slot| {
        let borrow = slot.borrow();
        let Some(surface) = borrow.as_ref() else {
            return POLL_MS;
        };
        let policy = current_runtime_policy(surface.preferences());
        if policy.pause_background_effects {
            250
        } else if policy.balanced {
            160
        } else {
            POLL_MS
        }
    })
}

fn window_title(lang: Language) -> &'static str {
    tr(lang, TITLE, "HarborDesk · 天氣", "HarborDesk · Weather")
}

fn apply_localized_captions(hwnd: HWND, lang: Language) {
    unsafe {
        SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr());
        for (id, caption) in [
            (ID_SEARCH, tr(lang, "查找候选", "搜尋候選", "Search")),
            (
                ID_USE,
                tr(lang, "使用所选地点", "使用所選地點", "Use Selected"),
            ),
            (ID_REFRESH, tr(lang, "刷新天气", "重新整理天氣", "Refresh")),
            (
                ID_SYSTEM,
                tr(lang, "使用系统位置", "使用系統位置", "System Location"),
            ),
            (
                ID_FORGET,
                tr(lang, "删除保存地点", "清除已存地點", "Forget Saved"),
            ),
        ] {
            let ctrl = GetDlgItem(hwnd, id);
            if ctrl != 0 {
                SetWindowTextW(ctrl, wide(caption).as_ptr());
            }
        }
    }
}

fn dpi_of(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    effective_dpi_scale(dpi, theme_scale())
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

struct Ui {
    session: Session,
    store: Option<Store>,
    query: String,
    batch: Option<SearchBatch>,
    candidates: Vec<Place>,
    selected: Option<usize>,
    tx: Option<Sender<Request>>,
    rx: Option<Receiver<Reply>>,
    search_ticket: u64,
    forecast_ticket: u64,
    pending_query: Option<String>,
    local_inflight: bool,
    net_inflight: u32,
    fix_inflight: bool,
    pending_fix: Option<harbor_location_provider::Pending>,
    note: String,
    timer_on: bool,
}

impl Ui {
    fn new(session: Session) -> Self {
        let note = session.load_detail.clone();
        Self {
            session,
            store: None,
            query: String::new(),
            batch: None,
            candidates: Vec::new(),
            selected: None,
            tx: None,
            rx: None,
            search_ticket: 0,
            forecast_ticket: 0,
            pending_query: None,
            local_inflight: false,
            net_inflight: 0,
            fix_inflight: false,
            pending_fix: None,
            note,
            timer_on: false,
        }
    }

    fn ensure_worker(&mut self) -> Result<(), String> {
        if self.tx.is_some() {
            return Ok(());
        }
        let (tx, requests) = mpsc::channel();
        let (replies, rx) = mpsc::channel();
        crate::spawn_worker(requests, replies);
        self.tx = Some(tx);
        self.rx = Some(rx);
        Ok(())
    }

    fn send(&mut self, request: Request) -> Result<(), String> {
        self.ensure_worker()?;
        self.tx
            .as_ref()
            .ok_or_else(|| "后台线程未启动".to_owned())?
            .send(request)
            .map_err(|_| "后台线程已退出".to_owned())
    }

    fn set_note(&mut self, note: impl Into<String>) {
        self.note = note.into();
    }

    fn busy(&self) -> bool {
        self.local_inflight || self.net_inflight > 0 || self.fix_inflight
    }

    fn current_label(&self) -> String {
        match &self.session.place {
            Some(place) => place.full_label(),
            None => "尚未选择地点".to_owned(),
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static FONTS: RefCell<Vec<HFONT>> = const { RefCell::new(Vec::new()) };
    static THEME: RefCell<Option<ThemeSurface>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn invalidate(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, null(), 0);
    }
}

fn text_of(hwnd: HWND, id: i32) -> String {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if control == 0 {
            return String::new();
        }
        let len = GetWindowTextLengthW(control);
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
    }
}

fn enable(hwnd: HWND, id: i32, on: bool) {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if control != 0 {
            EnableWindow(control, if on { 1 } else { 0 });
        }
    }
}

fn make_font(scale: f32, logical: i32, weight: i32, face: &str) -> HFONT {
    let face = wide(face);
    unsafe {
        CreateFontW(
            -px(logical, scale),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        )
    }
}

/// (title, body, small, bold) at the window's current DPI.
fn rebuild_fonts(hwnd: HWND) -> [HFONT; 4] {
    let scale = dpi_of(hwnd);
    let fonts = [
        make_font(scale, 26, FW_SEMIBOLD as i32, "Segoe UI"),
        make_font(scale, 14, FW_NORMAL as i32, "Segoe UI"),
        make_font(scale, 12, FW_NORMAL as i32, "Segoe UI"),
        make_font(scale, 18, FW_SEMIBOLD as i32, "Segoe UI"),
    ];
    let old_fonts: Vec<HFONT> = FONTS.with(|slot| {
        let mut slot = slot.borrow_mut();
        let old = slot.drain(..).collect();
        slot.extend(fonts.iter().copied().filter(|f| *f != 0));
        old
    });
    for (id, font) in [
        (ID_QUERY, 1usize),
        (ID_SEARCH, 1),
        (ID_LIST, 1),
        (ID_USE, 1),
        (ID_REFRESH, 1),
        (ID_SYSTEM, 1),
        (ID_FORGET, 1),
        (ID_CURRENT, 3),
    ] {
        if font < fonts.len() {
            unsafe {
                let control = GetDlgItem(hwnd, id);
                if control != 0 && fonts[font] != 0 {
                    SendMessageW(control, WM_SETFONT, fonts[font] as usize, 1);
                }
            }
        }
    }
    // Delete previous GDI fonts only after every child control has received WM_SETFONT.
    for old in old_fonts {
        if old != 0 {
            unsafe {
                DeleteObject(old as HGDIOBJ);
            }
        }
    }
    fonts
}

fn font(index: usize) -> HFONT {
    FONTS.with(|slot| slot.borrow().get(index).copied().unwrap_or(0))
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let make = |class: &str, caption: &str, style: u32, ex: u32, id: i32| -> HWND {
        unsafe {
            CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(caption).as_ptr(),
                style,
                0,
                0,
                10,
                10,
                hwnd,
                id as isize,
                instance,
                null(),
            )
        }
    };
    let edit = make(
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        WS_EX_CLIENTEDGE,
        ID_QUERY,
    );
    let search = make(
        "BUTTON",
        "查找候选",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        0,
        ID_SEARCH,
    );
    let list = make(
        "LISTBOX",
        "",
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | WS_HSCROLL
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32
            | LBS_HASSTRINGS as u32,
        WS_EX_CLIENTEDGE,
        ID_LIST,
    );
    let use_btn = make(
        "BUTTON",
        "使用所选地点",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        ID_USE,
    );
    let refresh = make(
        "BUTTON",
        "刷新天气",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        ID_REFRESH,
    );
    let system = make(
        "BUTTON",
        "使用系统位置",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        ID_SYSTEM,
    );
    let forget = make(
        "BUTTON",
        "删除保存地点",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        ID_FORGET,
    );
    let current = make("STATIC", "", WS_CHILD | WS_VISIBLE | 0x80, 0, ID_CURRENT); // SS_NOPREFIX
    for control in [
        edit, search, list, use_btn, refresh, system, forget, current,
    ] {
        if control == 0 {
            return Err(format!("创建控件失败：{}", std::io::Error::last_os_error()));
        }
    }
    unsafe {
        SendMessageW(
            list,
            LB_SETHORIZONTALEXTENT,
            px(1000, dpi_of(hwnd)) as usize,
            0,
        );
    }
    rebuild_fonts(hwnd);
    apply_localized_captions(hwnd, theme_language());
    Ok(())
}

fn layout(hwnd: HWND) {
    let scale = dpi_of(hwnd);
    let place = |id: i32, x: i32, y: i32, w: i32, h: i32| unsafe {
        let control = GetDlgItem(hwnd, id);
        if control != 0 {
            SetWindowPos(
                control,
                0,
                px(x, scale),
                px(y, scale),
                px(w, scale),
                px(h, scale),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    };
    place(ID_QUERY, PAD, 84, 560, 30);
    place(ID_SEARCH, 596, 84, 130, 30);
    place(ID_LIST, PAD, 158, 792, 168);
    place(ID_USE, PAD, 336, 150, 32);
    place(ID_REFRESH, 186, 336, 110, 32);
    place(ID_SYSTEM, 308, 336, 140, 32);
    place(ID_FORGET, 460, 336, 140, 32);
    place(ID_CURRENT, PAD, 402, 780, 28);
}

struct Snapshot {
    current: String,
    place: Option<Place>,
    weather: crate::WeatherView,
    note: String,
    batch_note: String,
    busy: bool,
    fixing: bool,
    has_selection: bool,
}

fn snapshot() -> Snapshot {
    with(|ui| Snapshot {
        current: ui.current_label(),
        place: ui.session.place.clone(),
        weather: ui.session.weather.clone(),
        note: ui.note.clone(),
        batch_note: ui
            .batch
            .as_ref()
            .map(|b| b.note.clone())
            .unwrap_or_default(),
        busy: ui.busy(),
        fixing: ui.fix_inflight,
        has_selection: ui.selected.is_some(),
    })
    .unwrap_or(Snapshot {
        current: String::new(),
        place: None,
        weather: crate::WeatherView::default(),
        note: String::new(),
        batch_note: String::new(),
        busy: false,
        fixing: false,
        has_selection: false,
    })
}

/// A text box in device pixels.
#[derive(Clone, Copy)]
struct TextBox {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

unsafe fn draw_text(dc: HDC, font: HFONT, color: u32, value: &str, area: TextBox, flags: u32) {
    if value.is_empty() {
        return;
    }
    let old = if font != 0 {
        SelectObject(dc, font as HGDIOBJ)
    } else {
        0
    };
    SetTextColor(dc, color);
    SetBkMode(dc, TRANSPARENT as i32);
    let mut rect = RECT {
        left: area.x,
        top: area.y,
        right: area.x + area.w,
        bottom: area.y + area.h,
    };
    DrawTextW(
        dc,
        wide(value).as_ptr(),
        -1,
        &mut rect,
        DT_LEFT | DT_TOP | DT_NOPREFIX | flags,
    );
    if old != 0 {
        SelectObject(dc, old);
    }
}

fn weather_line(view: &crate::WeatherView) -> String {
    match &view.data {
        Some(data) => format!(
            "{:.1}°C  ·  {}  ·  体感 {:.1}°C  ·  湿度 {}%  ·  风 {:.1} km/h{}",
            data.temperature_c,
            data.description(),
            data.apparent_c,
            data.humidity_pct,
            data.wind_kmh,
            if view.phase == crate::WeatherPhase::Loading {
                "  ·  正在刷新"
            } else {
                ""
            }
        ),
        None if view.phase == crate::WeatherPhase::Loading => "正在查询天气…".to_owned(),
        None => "尚无天气数据".to_owned(),
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        if dc == 0 {
            return;
        }
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let (w, h) = (client.right, client.bottom);

        // Double buffer: every repaint is complete before it reaches the screen,
        // so resizing never shows half-drawn labels.
        let mem = CreateCompatibleDC(dc);
        let bmp = if mem != 0 {
            CreateCompatibleBitmap(dc, w, h)
        } else {
            0
        };
        let mut old_bitmap: HGDIOBJ = 0;
        let target = if mem != 0 && bmp != 0 {
            old_bitmap = SelectObject(mem, bmp as HGDIOBJ);
            if old_bitmap == 0 {
                dc
            } else {
                mem
            }
        } else {
            dc
        };
        let palette = theme_palette();
        let lang = theme_language();
        let background = THEME.with(|slot| {
            slot.borrow()
                .as_ref()
                .map(ThemeSurface::brush)
                .unwrap_or_else(|| GetSysColorBrush(COLOR_WINDOW))
        });
        FillRect(target, &client, background);

        let scale = dpi_of(hwnd);
        let ink = palette.foreground;
        let muted = palette.muted;
        let snap = snapshot();
        let load_state =
            with(|ui| ui.session.load.unwrap_or(LoadState::Fresh)).unwrap_or(LoadState::Fresh);
        // Logical coordinates in, device pixels out; every label below shares
        // one DPI calculation.
        let label =
            |slot: usize, color: u32, value: &str, x: i32, y: i32, w: i32, h: i32, flags: u32| {
                let area = TextBox {
                    x: px(x, scale),
                    y: px(y, scale),
                    w: px(w, scale),
                    h: px(h, scale),
                };
                draw_text(target, font(slot), color, value, area, flags);
            };
        label(0, ink, window_title(lang), PAD, 18, 700, 34, DT_SINGLELINE);
        label(
            2,
            muted,
            tr(
                lang,
                "输入区、县、城市或经纬度，查找后从候选中选择地点。",
                "輸入區、縣、城市或經緯度，搜尋後從候選中選擇地點。",
                "Enter a district, city, or latitude/longitude, then choose from candidates.",
            ),
            PAD,
            54,
            780,
            20,
            DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        label(
            2,
            muted,
            tr(
                lang,
                "地点索引：GeoNames；离线未命中时查询 © OpenStreetMap 贡献者。",
                "地點索引：GeoNames；離線未命中時查詢 © OpenStreetMap 貢獻者。",
                "Index: GeoNames; online fallback © OpenStreetMap contributors.",
            ),
            PAD,
            118,
            780,
            18,
            DT_SINGLELINE,
        );

        label(
            1,
            muted,
            tr(lang, "当前地点", "目前地點", "Current Location"),
            PAD,
            380,
            200,
            18,
            DT_SINGLELINE,
        );
        label(
            2,
            muted,
            tr(
                lang,
                "天气数据：Open-Meteo (CC BY 4.0)",
                "天氣資料：Open-Meteo (CC BY 4.0)",
                "Weather data: Open-Meteo (CC BY 4.0)",
            ),
            PAD,
            538,
            780,
            18,
            DT_SINGLELINE,
        );

        let (source, coords) = match &snap.place {
            Some(place) => (
                place.source_note(),
                format!(
                    "WGS84 {:.5}, {:.5}  ·  数据来源：{}",
                    place.latitude,
                    place.longitude,
                    if place.source.is_local_data() {
                        "本地"
                    } else {
                        "联网"
                    }
                ),
            ),
            None => (
                format!("{} · 刷新不会使用 IP 猜测地点", load_state.note()),
                String::new(),
            ),
        };
        label(
            2,
            muted,
            &source,
            PAD,
            432,
            780,
            18,
            DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        label(
            2,
            muted,
            &coords,
            PAD,
            450,
            780,
            18,
            DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        label(
            3,
            ink,
            &weather_line(&snap.weather),
            PAD,
            478,
            780,
            26,
            DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        let headline = snap.weather.headline();
        let detail = if snap.weather.detail.is_empty() {
            headline.to_owned()
        } else {
            format!("{headline}  ·  {}", snap.weather.detail)
        };
        label(
            2,
            if snap.weather.is_stale() { muted } else { ink },
            &detail,
            PAD,
            508,
            780,
            20,
            DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let mut note = snap.note.clone();
        if snap.fixing {
            note = "正在等待 Windows 位置服务；失败会保留原地点，不会改用 IP 猜测。".to_owned();
        } else if snap.busy {
            if !note.is_empty() {
                note.push_str("  ·  后台查询中，界面仍可操作");
            } else {
                note = "后台查询中，界面仍可操作".to_owned();
            }
        }
        label(
            2,
            muted,
            &note,
            PAD,
            566,
            780,
            40,
            DT_WORDBREAK | DT_END_ELLIPSIS,
        );
        if !snap.batch_note.is_empty() {
            label(
                2,
                muted,
                &snap.batch_note,
                PAD,
                138,
                780,
                18,
                DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        if target == mem {
            BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        }
        if mem != 0 {
            if old_bitmap != 0 {
                SelectObject(mem, old_bitmap);
            }
            DeleteDC(mem);
        }
        if bmp != 0 {
            DeleteObject(bmp as HGDIOBJ);
        }
        EndPaint(hwnd, &ps);
    }
}

fn candidate_line(place: &Place) -> String {
    let accuracy = place
        .accuracy_m
        .filter(|m| *m > 0.0)
        .map(|m| format!(" · 精度 ±{} 米", fmt_accuracy(m)))
        .unwrap_or_default();
    format!(
        "{}  [{}]  {:.5}, {:.5}{}",
        place.full_label(),
        place.source.badge(),
        place.latitude,
        place.longitude,
        accuracy
    )
}

fn populate(hwnd: HWND, places: &[Place]) {
    unsafe {
        let list = GetDlgItem(hwnd, ID_LIST);
        if list == 0 {
            return;
        }
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        for place in places {
            SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                wide(&candidate_line(place)).as_ptr() as isize,
            );
        }
        // A search never preselects a row: the first candidate must not become
        // the choice by accident. -1 clears the selection.
        SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
    }
    with(|ui| {
        ui.candidates = places.to_vec();
        ui.selected = None;
    });
}

fn sync_controls(hwnd: HWND) {
    if let Some(label) = with(|ui| ui.current_label()) {
        if text_of(hwnd, ID_CURRENT) != label {
            unsafe {
                SetWindowTextW(GetDlgItem(hwnd, ID_CURRENT), wide(&label).as_ptr());
            }
        }
    }
    let (has_selection, has_place, fixing, busy) = with(|ui| {
        (
            ui.selected.and_then(|i| ui.candidates.get(i)).is_some(),
            ui.session.place.is_some(),
            ui.fix_inflight,
            ui.busy(),
        )
    })
    .unwrap_or((false, false, false, false));
    // Search stays enabled while a request runs: a newer query supersedes the
    // old one through its ticket instead of being blocked by it.
    enable(hwnd, ID_USE, has_selection);
    let forecast_busy =
        with(|ui| ui.session.weather.phase == crate::WeatherPhase::Loading).unwrap_or(false);
    enable(hwnd, ID_REFRESH, has_place && !forecast_busy);
    enable(hwnd, ID_FORGET, has_place);
    enable(hwnd, ID_SYSTEM, !fixing);
    // The poll timer only runs while replies are outstanding; a request that
    // starts after the timer stopped must re-arm it.
    if busy {
        let running = with(|ui| ui.timer_on).unwrap_or(false);
        if !running {
            unsafe {
                SetTimer(hwnd, POLL_TIMER, poll_interval_ms(), None);
            }
            with(|ui| ui.timer_on = true);
        }
    }
}

fn start_search(hwnd: HWND) {
    let query = text_of(hwnd, ID_QUERY).trim().to_owned();
    if query.is_empty() {
        with(|ui| ui.set_note("请输入区、县或城市；也可输入“纬度, 经度”。"));
        return;
    }
    with(|ui| ui.query = query.clone());
    let coordinates = match parse_coordinates(&query) {
        Ok(coordinates) => coordinates,
        Err(error) => {
            with(|ui| ui.set_note(error));
            invalidate(hwnd);
            return;
        }
    };
    if let Some((lat, lon)) = coordinates {
        let place = Place::manual(lat, lon);
        let batch = SearchBatch {
            kind: SearchKind::Manual,
            places: vec![place],
            note: "本地解析的坐标；不联网解析地名".to_owned(),
        };
        populate(hwnd, &batch.places);
        with(|ui| {
            ui.batch = Some(batch);
            ui.local_inflight = false;
            ui.pending_query = None;
            ui.search_ticket = ui.search_ticket.wrapping_add(1);
            ui.set_note("坐标已在本地校验；选中后点“使用所选地点”。");
        });
        sync_controls(hwnd);
        invalidate(hwnd);
        return;
    }
    let ticket = with(|ui| {
        ui.search_ticket = ui.search_ticket.wrapping_add(1);
        ui.pending_query = Some(query.clone());
        ui.local_inflight = true;
        ui.set_note(format!("正在离线 GeoNames 中国索引中查找“{query}”…"));
        ui.search_ticket
    })
    .unwrap_or(0);
    let sent = with(|ui| {
        ui.send(Request::SearchLocal {
            ticket,
            query: query.clone(),
        })
    });
    if let Some(Err(error)) = sent {
        with(|ui| {
            ui.local_inflight = false;
            ui.set_note(error);
        });
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

/// Commits the highlighted candidate. This is the only path that writes the
/// selection file; search, refresh, startup and system-location replies never
/// call it on their own.
fn commit_selected(hwnd: HWND) {
    let place = with(|ui| {
        ui.selected
            .and_then(|index| ui.candidates.get(index))
            .cloned()
    })
    .flatten();
    let Some(place) = place else {
        with(|ui| ui.set_note("先在候选列表中选中一行，再点“使用所选地点”。"));
        invalidate(hwnd);
        return;
    };
    let saved = with(|ui| {
        let store = ui.store.as_ref().ok_or("无法访问本地配置目录")?;
        ui.session.confirm(place.clone(), store)
    })
    .unwrap_or_else(|| Err("天气窗口已经关闭".to_owned()));
    if let Err(error) = saved {
        with(|ui| ui.set_note(format!("无法保存地点：{error}")));
        invalidate(hwnd);
        return;
    }
    let label = place.full_label();
    with(|ui| {
        ui.set_note(format!("已保存并选择：{label}"));
    });
    start_forecast(hwnd);
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn start_forecast(hwnd: HWND) {
    if with(|ui| ui.session.weather.phase == crate::WeatherPhase::Loading) == Some(true) {
        return;
    }
    let target = with(|ui| ui.session.begin_refresh()).flatten();
    let Some(place) = target else {
        with(|ui| ui.set_note("尚未选择地点；刷新不会猜测位置。"));
        invalidate(hwnd);
        return;
    };
    let ticket = with(|ui| {
        ui.forecast_ticket = ui.forecast_ticket.wrapping_add(1);
        ui.net_inflight = ui.net_inflight.saturating_add(1);
        ui.forecast_ticket
    })
    .unwrap_or(0);
    if let Some(Err(error)) = with(|ui| {
        ui.send(Request::Forecast {
            ticket,
            place: place.clone(),
        })
    }) {
        with(|ui| {
            ui.net_inflight = ui.net_inflight.saturating_sub(1);
            ui.session
                .weather
                .failure(&FetchError::Network(error.clone()));
            ui.set_note(format!("无法启动天气请求：{error}"));
        });
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn request_system_fix(hwnd: HWND) {
    // Either flag or handle means an attempt is live; overwriting a stored
    // handle here would drop COM references while the borrow is held.
    let already = with(|ui| ui.fix_inflight || ui.pending_fix.is_some());
    if already == Some(true) {
        return;
    }
    // The consent dialog must be requested by the visible foreground window's
    // UI thread. This runs inside the button's WM_COMMAND, so it is exactly
    // that thread; no worker and no hidden window is involved.
    match harbor_location_provider::start(hwnd) {
        Ok(pending) => {
            // The handle is moved through a local so a vanished panel state
            // (window closing) leaves it to be dropped outside the borrow;
            // its COM teardown must not run while the `RefCell` is held.
            let mut slot = Some(pending);
            let stored = with(|ui| {
                ui.pending_fix = slot.take();
                ui.fix_inflight = true;
                ui.set_note(
                    "正在等待 Windows 位置授权与系统定位（失败保留原地点，不会改用 IP 猜测）…",
                );
            });
            if stored.is_none() {
                // No panel state: the attempt cannot be tracked, so cancel it
                // here rather than leaving a live COM operation behind.
                if let Some(mut pending) = slot.take() {
                    pending.cancel();
                }
            }
            drop(slot);
        }
        Err(error) => {
            with(|ui| {
                ui.fix_inflight = false;
                ui.set_note(format!("无法开始系统定位：{error}（保留原地点）"));
            });
        }
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

/// Applies one completed (or refused) system-location attempt to the candidate
/// list. A success only becomes a candidate; it never replaces the committed
/// place, and a failure leaves everything the user selected untouched.
fn apply_system_fix(hwnd: HWND, result: Result<crate::SystemFix, String>) {
    let update = crate::fixflow::classify(result);
    // Detach the finished handle while the borrow is held, but drop it after
    // the borrow ends: even a terminal session owns COM references whose
    // release must not run inside the panel's `RefCell`.
    let finished = with(|ui| {
        ui.fix_inflight = false;
        let finished = ui.pending_fix.take();
        if let Some(place) = update.candidate {
            let line = candidate_line(&place);
            ui.search_ticket = ui.search_ticket.wrapping_add(1);
            ui.pending_query = None;
            ui.local_inflight = false;
            ui.batch = Some(SearchBatch {
                kind: SearchKind::System,
                places: vec![place.clone()],
                note: "Windows 位置服务 · 需手动确认".to_owned(),
            });
            ui.candidates = vec![place];
            ui.selected = None;
            unsafe {
                let list = GetDlgItem(hwnd, ID_LIST);
                SendMessageW(list, LB_RESETCONTENT, 0, 0);
                SendMessageW(list, LB_ADDSTRING, 0, wide(&line).as_ptr() as isize);
                SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
            }
        }
        ui.set_note(update.note);
        finished
    })
    .flatten();
    drop(finished);
    sync_controls(hwnd);
    invalidate(hwnd);
}

/// Whether a polled handle may go back into the panel. A re-entrant COM
/// callback (or `WM_CLOSE`) may have replaced or cancelled the attempt while
/// the borrow was released; in that case the old handle must be dropped, not
/// reinstated, or the UI would track a session that no longer owns the slot.
fn reinstate_allowed(same_window: bool, slot_occupied: bool, fix_inflight: bool) -> bool {
    same_window && !slot_occupied && fix_inflight
}

/// Removes the in-flight handle and clears the flag before any COM cancel.
fn take_pending_for_close(ui: &mut Ui) -> Option<harbor_location_provider::Pending> {
    let pending = ui.pending_fix.take();
    ui.fix_inflight = false;
    pending
}

fn forget_place(hwnd: HWND) {
    let cleared = with(|ui| {
        ui.store
            .as_ref()
            .ok_or_else(|| "无法访问本地配置目录".to_owned())?
            .clear()
    })
    .unwrap_or_else(|| Err("天气窗口已经关闭".to_owned()));
    match cleared {
        Ok(()) => {
            with(|ui| {
                ui.session.forget();
                ui.session.load_detail = LoadState::Fresh.note().to_owned();
                ui.set_note("已删除保存的地点；不会自动选择新的地点。");
            });
        }
        Err(error) => {
            with(|ui| ui.set_note(format!("删除保存地点失败：{error}")));
        }
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn handle_reply(hwnd: HWND, reply: Reply) {
    match reply {
        Reply::Local { ticket, batch } => {
            let fallback = with(|ui| {
                if ticket != ui.search_ticket {
                    return None;
                }
                ui.local_inflight = false;
                Some(ui.pending_query.clone())
            })
            .flatten();
            let Some(fallback) = fallback else {
                return;
            };
            if !batch.places.is_empty() {
                populate(hwnd, &batch.places);
                with(|ui| {
                    ui.pending_query = None;
                    ui.batch = Some(batch.clone());
                    ui.set_note(format!(
                        "{}。请选中一行后确认；不会自动采用第一个。",
                        batch.note
                    ));
                });
                sync_controls(hwnd);
                invalidate(hwnd);
                return;
            }
            let query = fallback.unwrap_or_default();
            let ticket = with(|ui| {
                ui.search_ticket = ui.search_ticket.wrapping_add(1);
                ui.net_inflight = ui.net_inflight.saturating_add(1);
                ui.set_note(format!(
                    "离线索引未命中；正在在线 OpenStreetMap 查找“{query}”…"
                ));
                ui.search_ticket
            })
            .unwrap_or(0);
            if let Some(Err(error)) = with(|ui| {
                ui.send(Request::SearchOnline {
                    ticket,
                    query: query.clone(),
                })
            }) {
                with(|ui| {
                    ui.net_inflight = ui.net_inflight.saturating_sub(1);
                    ui.pending_query = None;
                    ui.set_note(format!("无法启动在线查询：{error}"));
                });
            }
            sync_controls(hwnd);
            invalidate(hwnd);
        }
        Reply::Online { ticket, result } => {
            let current = with(|ui| {
                ui.net_inflight = ui.net_inflight.saturating_sub(1);
                ticket == ui.search_ticket
            });
            if current != Some(true) {
                return;
            }
            with(|ui| {
                ui.pending_query = None;
            });
            match result {
                Ok(batch) => {
                    populate(hwnd, &batch.places);
                    with(|ui| {
                        ui.set_note(format!("{}。当前地点不会因搜索结果自动改变。", batch.note));
                        ui.batch = Some(batch);
                    });
                }
                Err(error) => {
                    populate(hwnd, &[]);
                    with(|ui| {
                        ui.batch = None;
                        ui.set_note(format!(
                            "离线索引未命中，在线查询失败：{}（当前地点未改变）",
                            error.user_message()
                        ));
                    });
                }
            }
            sync_controls(hwnd);
            invalidate(hwnd);
        }
        Reply::Forecast {
            ticket,
            place,
            result,
        } => {
            let accepted = with(|ui| {
                ui.net_inflight = ui.net_inflight.saturating_sub(1);
                if ticket != ui.forecast_ticket || ui.session.place.as_ref() != Some(&place) {
                    // A reply for a place the user already left is dropped
                    // before it can touch the view, not merely ignored after.
                    return false;
                }
                let accepted = ui.session.apply_forecast(&place, result.clone());
                if accepted {
                    if let (Some(store), Ok(weather)) = (&ui.store, &result) {
                        if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                            let _ = store.share(&place, weather, now.as_secs());
                        }
                    }
                    ui.set_note(match &result {
                        Ok(_) => format!("天气已更新：{}", place.full_label()),
                        Err(error) => {
                            format!("{}：{}（地点未改变）", error.kind(), error.user_message())
                        }
                    });
                }
                accepted
            })
            .unwrap_or(false);
            if accepted {
                sync_controls(hwnd);
                invalidate(hwnd);
            }
        }
        Reply::SystemFix(result) => {
            apply_system_fix(hwnd, result);
        }
    }
}

fn poll(hwnd: HWND) -> bool {
    // The system-location attempt is owned by this thread; polling it here is
    // the only place its COM objects are touched. The handle is moved out of
    // the `RefCell` before the COM call: `poll` may re-enter COM, and holding
    // the UI borrow across it would panic if a callback touched the panel.
    let mut pending = with(|ui| ui.pending_fix.take()).flatten();
    let fix_poll = pending.as_mut().map(|pending| pending.poll());
    let same_window = pending
        .as_ref()
        .map(|pending| pending.window() == hwnd)
        .unwrap_or(false);
    let still_current = with(|ui| {
        // Put it back only if it still belongs to this window, no re-entrant
        // path replaced it, and the attempt is still current. `take` moves
        // the handle into the slot without dropping anything while the
        // borrow is held.
        let slot_occupied = ui.pending_fix.is_some();
        if reinstate_allowed(same_window, slot_occupied, ui.fix_inflight) {
            ui.pending_fix = pending.take();
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    // A stale handle is dropped here, outside the UI borrow, because
    // `Session::drop` cancels the COM operation.
    drop(pending);
    // A result only reaches the panel while that attempt is still installed.
    // If a re-entrant close removed it, the drop already cancelled the COM
    // operation and updating the UI afterwards would be a post-close write.
    if still_current {
        match fix_poll {
            Some(harbor_location_provider::Poll::Pending) => {}
            Some(harbor_location_provider::Poll::Ready(fix)) => {
                apply_system_fix(
                    hwnd,
                    Ok(crate::SystemFix {
                        latitude: fix.latitude,
                        longitude: fix.longitude,
                        accuracy_m: fix.accuracy_m,
                    }),
                );
            }
            Some(harbor_location_provider::Poll::Failed(error)) => {
                apply_system_fix(hwnd, Err(error.to_string()));
            }
            None => {}
        }
    }
    loop {
        let reply = with(|ui| ui.rx.as_ref().and_then(|rx| rx.try_recv().ok())).flatten();
        match reply {
            Some(reply) => handle_reply(hwnd, reply),
            None => break,
        }
    }
    let active = with(|ui| ui.busy()).unwrap_or(false);
    if active {
        unsafe {
            SetTimer(hwnd, POLL_TIMER, POLL_MS, None);
        }
        with(|ui| ui.timer_on = true);
    } else {
        with(|ui| ui.timer_on = false);
        unsafe {
            KillTimer(hwnd, POLL_TIMER);
        }
    }
    active
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => {
                layout(hwnd);
                sync_controls(hwnd);
                apply_skin(hwnd);
                0
            }
            Err(error) => {
                report(&error);
                -1
            }
        },
        WM_SIZE => {
            layout(hwnd);
            invalidate(hwnd);
            0
        }
        WM_DPICHANGED => {
            if lp != 0 {
                // Windows supplies the suggested window rect for the new DPI.
                let suggested = unsafe { &*(lp as *const RECT) };
                unsafe {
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
            }
            layout(hwnd);
            rebuild_fonts(hwnd);
            invalidate(hwnd);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let is_edit = msg != WM_CTLCOLORSTATIC;
            THEME.with(|slot| {
                if let Some(surface) = slot.borrow().as_ref() {
                    surface.ctl_color(wp as HDC, is_edit)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
                }
            })
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        m if m == preferences_changed_message() => {
            reload_preferences(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let code = ((wp >> 16) & 0xffff) as u32;
            match (id, code) {
                (ID_SEARCH, BN_CLICKED) => start_search(hwnd),
                (ID_USE, BN_CLICKED) => commit_selected(hwnd),
                (ID_REFRESH, BN_CLICKED) => start_forecast(hwnd),
                (ID_SYSTEM, BN_CLICKED) => request_system_fix(hwnd),
                (ID_FORGET, BN_CLICKED) => forget_place(hwnd),
                (ID_LIST, LBN_SELCHANGE) => {
                    let index = unsafe {
                        let list = GetDlgItem(hwnd, ID_LIST);
                        SendMessageW(list, LB_GETCURSEL, 0, 0)
                    };
                    with(|ui| {
                        ui.selected = if index >= 0 {
                            Some(index as usize)
                        } else {
                            None
                        };
                    });
                    sync_controls(hwnd);
                    invalidate(hwnd);
                }
                (ID_QUERY, _) => {
                    // Enter inside the edit arrives as IDOK through the dialog
                    // manager; nothing else about the edit needs handling.
                }
                _ => {}
            }
            0
        }
        WM_TIMER if wp == POLL_TIMER => {
            poll(hwnd);
            0
        }
        WM_CLOSE => {
            // Clear the UI state first, then cancel outside the borrow:
            // `cancel` calls back into COM (`IAsyncInfo::Cancel/Close`) and
            // must not run while the panel's `RefCell` is borrowed.
            let mut pending = with(take_pending_for_close).flatten();
            if let Some(pending) = pending.as_mut() {
                pending.cancel();
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, POLL_TIMER);
                PostQuitMessage(0);
            }
            // Take the whole panel out of the `RefCell` first. Dropping a
            // still-installed `Pending` calls COM cancel/release, which must
            // not happen while the state borrow is held.
            let ui = STATE.with(|state| state.borrow_mut().take());
            if let Some(mut ui) = ui {
                let mut pending = ui.pending_fix.take();
                if let Some(pending) = pending.as_mut() {
                    pending.cancel();
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn reload_preferences(hwnd: HWND) {
    let lang = THEME.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if let Some(surface) = borrow.as_mut() {
            let _ = surface.reload_from_env();
            surface.language()
        } else {
            let surface = ThemeSurface::from_env();
            let lang = surface.language();
            *borrow = Some(surface);
            lang
        }
    });
    apply_localized_captions(hwnd, lang);
    apply_skin(hwnd);
    rebuild_fonts(hwnd);
    layout(hwnd);
    if with(|ui| ui.timer_on).unwrap_or(false) {
        unsafe {
            SetTimer(hwnd, POLL_TIMER, poll_interval_ms(), None);
        }
    }
    unsafe {
        InvalidateRect(hwnd, null(), 1);
    }
}

fn apply_skin(hwnd: HWND) {
    let palette = THEME.with(|slot| {
        let mut borrow = slot.borrow_mut();
        borrow.get_or_insert_with(ThemeSurface::from_env).palette()
    });
    let opts = harbor_app_preferences::ui_kit::SkinOptions {
        primary_ids: &[ID_SEARCH, ID_USE],
        tonal_ids: &[ID_REFRESH, ID_SYSTEM],
        danger_ids: &[ID_FORGET],
        control_bg: None,
        card_child_ids: &[],
    };
    harbor_app_preferences::ui_kit::skin_window(hwnd, palette, &opts);
}

fn register() -> Result<(), String> {
    unsafe {
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "注册窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

fn build(visible: bool) -> Result<HWND, String> {
    register()?;
    let (scale, title) = THEME.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let surface = borrow.get_or_insert_with(ThemeSurface::from_env);
        (surface.interface_scale(), window_title(surface.language()))
    });
    unsafe {
        let style = (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN) & !WS_THICKFRAME & !WS_MAXIMIZEBOX;
        let dpi = GetDpiForSystem().max(96);
        let eff = effective_dpi_scale(dpi, scale);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: px(CLIENT_W, eff),
            bottom: px(CLIENT_H, eff),
        };
        if AdjustWindowRectExForDpi(&mut rect, style, 0, WS_EX_CONTROLPARENT, dpi) == 0 {
            return Err(format!(
                "计算窗口尺寸失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            wide(CLASS).as_ptr(),
            wide(title).as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            0,
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd == 0 {
            return Err(format!("创建窗口失败：{}", std::io::Error::last_os_error()));
        }
        if visible {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
        }
        Ok(hwnd)
    }
}

fn drop_state() {
    // `take` ends the borrow at the end of the statement; the returned `Ui`
    // is dropped only afterwards. Dropping it may release COM references, so
    // it must not happen while the `RefCell` is still borrowed.
    let ui = STATE.with(|state| state.borrow_mut().take());
    drop(ui);
    THEME.with(|slot| slot.borrow_mut().take());
    FONTS.with(|slot| {
        for font in slot.borrow_mut().drain(..) {
            if font != 0 {
                unsafe {
                    DeleteObject(font as HGDIOBJ);
                }
            }
        }
    });
}

/// Installs a new panel state. The previous `Ui` (if any) is dropped after the
/// borrow ends, for the same COM-release reason as [`drop_state`].
fn install_state(ui: Ui) {
    let old = STATE.with(|state| state.borrow_mut().replace(ui));
    drop(old);
}

pub fn run() -> Result<(), String> {
    unsafe {
        // Per-monitor v2 keeps the layout crisp when the window moves between
        // monitors with different scaling. Older Windows rejects the call and
        // falls back to the process default; that is not fatal.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let session = crate::load_session();
    let mut ui = Ui::new(session);
    ui.store = Store::from_env().ok();
    install_state(ui);
    let hwnd = match build(true) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let has_place = with(|ui| ui.session.place.is_some()).unwrap_or(false);
    if has_place {
        start_forecast(hwnd);
    } else {
        with(|ui| {
            ui.set_note(
                "手动输入区、县或城市并选中候选；或点“使用系统位置”。刷新不会使用 IP 猜测。",
            )
        });
    }
    invalidate(hwnd);
    unsafe {
        let mut msg: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result == -1 {
                let error = format!("消息循环失败：{}", std::io::Error::last_os_error());
                drop_state();
                return Err(error);
            }
            if result == 0 {
                break;
            }
            // Gives Tab traversal and Enter-on-default-button without a dialog
            // resource.
            if IsDialogMessageW(hwnd, &msg) != 0 {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop_state();
    Ok(())
}

/// Builds the real window without showing it, checks that it stays invisible,
/// and exercises candidate rendering from the bundled index. No store, no
/// socket, no location provider, no user profile.
pub fn self_check() -> Result<(), String> {
    crate::inactive::run(check_window)
}

fn check_window() -> Result<(), String> {
    let session = Session {
        load: Some(LoadState::Fresh),
        load_detail: LoadState::Fresh.note().to_owned(),
        ..Session::default()
    };
    install_state(Ui::new(session));
    let hwnd = match build(false) {
        Ok(hwnd) => hwnd,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let result = (|| -> Result<(), String> {
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("自检窗口不应显示".to_owned());
        }
        let batch = local_search("朝阳区", 12);
        if batch.places.len() < 2 {
            return Err("同名区县没有同时进入候选列表".to_owned());
        }
        populate(hwnd, &batch.places);
        let list = unsafe { GetDlgItem(hwnd, ID_LIST) };
        if list == 0 {
            return Err("候选列表控件不存在".to_owned());
        }
        let count = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) };
        if count < 2 {
            return Err("候选列表为空".to_owned());
        }
        // Hidden-window regression for the location entry: the real click
        // handler is invoked, but the entry check must reject an invisible
        // window before any WinRT object exists. No consent request, sensor or
        // platform service is reached by this call.
        let current_before = snapshot().current;
        request_system_fix(hwnd);
        let after_entry = snapshot();
        if after_entry.fixing {
            return Err("隐藏窗口不应进入系统定位等待状态".to_owned());
        }
        if !after_entry.note.contains("保留原地点") {
            return Err(format!("隐藏窗口入口失败未保留地点：{}", after_entry.note));
        }
        if after_entry.current != current_before {
            return Err("隐藏窗口入口失败改变了当前地点".to_owned());
        }
        let count_after = unsafe { SendMessageW(list, LB_GETCOUNT, 0, 0) };
        if count_after != count {
            return Err("隐藏窗口入口失败改变了候选列表".to_owned());
        }
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("入口回归后窗口不应变为可见".to_owned());
        }
        let cursor = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
        if cursor != -1 {
            return Err("候选列表不应自动选中第一行".to_owned());
        }
        let mut buffer = vec![0u16; 512];
        let copied =
            unsafe { SendMessageW(list, LB_GETTEXT, 1, buffer.as_mut_ptr() as isize) } as usize;
        let line = String::from_utf16_lossy(&buffer[..copied.min(buffer.len())]);
        if !line.contains("GeoNames") || !line.contains(',') {
            return Err(format!("候选行缺少来源或坐标：{line}"));
        }
        let mut client: RECT = unsafe { zeroed() };
        unsafe {
            GetClientRect(hwnd, &mut client);
        }
        if client.right <= 0 || client.bottom <= 0 {
            return Err("窗口客户区无效".to_owned());
        }
        let mut snap = snapshot();
        snap.busy = false;
        if snap.has_selection {
            return Err("自检不应有已选中的候选".to_owned());
        }
        let query_ctrl = unsafe { GetDlgItem(hwnd, ID_QUERY) };
        let font_before = unsafe { SendMessageW(query_ctrl, WM_GETFONT, 0, 0) } as HFONT;
        let rebuilt = rebuild_fonts(hwnd);
        let font_after = unsafe { SendMessageW(query_ctrl, WM_GETFONT, 0, 0) } as HFONT;
        if font_after == 0 || font_after != rebuilt[1] {
            return Err("重建字体后控件未切换到新 HFONT".to_owned());
        }
        let mut lf: LOGFONTW = unsafe { zeroed() };
        if unsafe {
            GetObjectW(
                font_after as HGDIOBJ,
                size_of::<LOGFONTW>() as i32,
                (&mut lf as *mut LOGFONTW).cast(),
            )
        } <= 0
        {
            return Err("重建后的天气控件 HFONT 无效".to_owned());
        }
        if font_before != 0
            && font_before != font_after
            && unsafe {
                GetObjectW(
                    font_before as HGDIOBJ,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } != 0
        {
            return Err("旧天气控件 HFONT 未在切换后释放".to_owned());
        }
        Ok(())
    })();
    unsafe {
        DestroyWindow(hwnd);
    }
    // DestroyWindow posts WM_QUIT on this thread; drain it so a later caller
    // message loop does not exit before its first message.
    unsafe {
        let mut msg: MSG = zeroed();
        while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {}
    }
    drop_state();
    result
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod acceptance_tests;

pub fn report(error: &str) {
    unsafe {
        MessageBoxW(
            0,
            wide(error).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_window_self_check_exercises_entry_without_consent() {
        // The window is created with `visible = false`; `request_system_fix`
        // runs the production entry check, which must refuse it before any
        // WinRT call. This is the offline regression for the foreground-only
        // consent rule.
        self_check().expect("hidden window self-check");
    }

    #[test]
    fn poll_handle_is_not_reinstated_after_a_reentrant_replacement() {
        // A COM callback or WM_CLOSE may have installed a new attempt or
        // cleared the flag while the UI borrow was released. The old handle
        // must then be dropped (which cancels it), never reinstated.
        assert!(reinstate_allowed(true, false, true));
        assert!(
            !reinstate_allowed(true, true, true),
            "slot already replaced"
        );
        assert!(
            !reinstate_allowed(true, false, false),
            "close cleared the flag"
        );
        assert!(
            !reinstate_allowed(false, false, true),
            "original window is gone"
        );
    }

    #[test]
    fn close_clears_state_before_cancel_and_is_idempotent() {
        let mut ui = Ui::new(Session::default());
        ui.fix_inflight = true;
        let taken = take_pending_for_close(&mut ui);
        assert!(taken.is_none(), "no handle was in flight");
        assert!(!ui.fix_inflight, "flag cleared before the COM cancel");
        assert!(ui.pending_fix.is_none());
        // A second close (or a late WM_CLOSE) has nothing left to cancel.
        assert!(take_pending_for_close(&mut ui).is_none());
        assert!(!ui.fix_inflight);
    }
}
