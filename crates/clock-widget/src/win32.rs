//! Native Win32 window. Pure rules stay in `rules.rs`; this file only moves
//! pixels, reads the clock, and translates button clicks into rule calls.

use crate::appearance::{Family, Material, Preferences, Style, SCALES};
use crate::config::Config;
use crate::format::format_duration_ms;
use crate::persistence::Journal;
use crate::rules::{Phase, TimerState};
use crate::store::{self, Record, Store};
use harbor_widget_layout::instance::{acquire, Instance};
use harbor_widget_layout::{native as frame, Kind, Prefs, Store as LayoutStore};
use std::cell::{Cell, RefCell};
use std::mem::zeroed;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime},
    },
    UI::{
        HiDpi::{
            GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.ClockWidget.v4";
const APPEARANCE_FILE: &str = "clock-appearance-v1.json";
const TITLE: &str = "HarborDesk · 时钟";
const TITLE_DONE: &str = "HarborDesk · 时钟 · 倒计时结束";

const TIMER_ID: usize = 1;
const ID_EDIT: i32 = 2001;
// IDOK lets IsDialogMessageW turn Enter in the edit into a click on "开始".
const ID_START: i32 = 1;
const ID_PAUSE: i32 = 2003;
const ID_RESUME: i32 = 2004;
const ID_RESET: i32 = 2005;

const PAD: i32 = 24;

const DEFAULT_STATUS: &str = "输入秒数，点“开始”。暂停后可从剩余时间恢复。";
const DONE_STATUS: &str = "时间到了。点“开始”重新计时，或点“重置”清除提示。";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn px(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

fn dpi_of(hwnd: HWND) -> f32 {
    frame::client_scale(hwnd, base_size())
}

fn base_size() -> [i32; 2] {
    with(|w| w.appearance.client_size([w.cfg.client_w, w.cfg.client_h])).unwrap_or([460, 520])
}

/// FILETIME is 100 ns ticks since 1601-01-01. Unix epoch offset is fixed.
fn now_unix_ms() -> i64 {
    if let Some(fixed) = TEST_CLOCK.with(|slot| slot.get()) {
        return fixed;
    }
    let mut ft: FILETIME = unsafe { zeroed() };
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    ((ticks as i128 - 116_444_736_000_000_000i128) / 10_000) as i64
}

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    cfg: Config,
    appearance: Preferences,
    appearance_store: Option<Journal<Preferences>>,
    appearance_read_only: bool,
    material_status: String,
    timer: TimerState,
    finished: bool,
    status: String,
    store: Option<Store>,
    read_only: bool,
    retry_expiry: Option<std::time::Instant>,
    shown_seconds: Option<(i64, i64)>,
}

impl Widget {
    fn new(cfg: Config) -> Self {
        Self {
            style_identity: None,
            cfg,
            appearance: Preferences::default(),
            appearance_store: None,
            appearance_read_only: false,
            material_status: String::new(),
            timer: TimerState::new(),
            finished: false,
            status: DEFAULT_STATUS.to_owned(),
            store: None,
            read_only: false,
            retry_expiry: None,
            shown_seconds: None,
        }
    }

    fn load(mut self, dir: &std::path::Path) -> Self {
        self.style_identity = harbor_widget_style::runtime::Identity::new(
            dir,
            harbor_widget_style::Kind::Clock,
            "primary",
        )
        .ok();
        match Store::open(dir) {
            Ok(store) => {
                if let Some(r) = &store.saved {
                    // Store only hands out validated records.
                    self.timer = TimerState::restore(&r.timer).expect("validated timer");
                    self.cfg.initial_seconds = r.last_seconds;
                    self.cfg.position = r.position.or(self.cfg.position);
                    match self.timer.phase() {
                        Phase::Running => self.status = "已恢复原来的截止时间。".into(),
                        Phase::Paused => self.status = "倒计时已暂停，点“恢复”继续计时。".into(),
                        Phase::Idle => {}
                    }
                }
                self.store = Some(store);
            }
            Err(e) => {
                self.read_only = true;
                self.status = format!("只读时钟：{e}。原配置已保留。");
            }
        }
        match Journal::<Preferences>::open(dir, APPEARANCE_FILE) {
            Ok(store) => {
                if let Some(p) = &store.value {
                    self.appearance = p.clone();
                } else {
                    // Only the first instance reads S36's shared layout; it never writes it.
                    let layout = if dir == store::directory().unwrap_or_default() {
                        match LayoutStore::open(Kind::Clock) {
                            Ok(s) => Some((s.prefs().locked, s.prefs().scale)),
                            Err(e) => {
                                self.appearance_read_only = true;
                                self.status = format!("旧布局读取失败：{e}");
                                None
                            }
                        }
                    } else {
                        None
                    };
                    self.appearance = Preferences::migrate(self.cfg.position, layout);
                }
                self.appearance.style = self.appearance.style.shown();
                self.cfg.position = self.appearance.active().position.or(self.cfg.position);
                self.appearance_store = Some(store);
            }
            Err(e) => {
                self.appearance_read_only = true;
                self.status = format!("外观只读：{e}。原文件已保留。");
            }
        }
        self
    }

    fn commit(&mut self, next: TimerState, seconds: f64, pos: Option<(i32, i32)>) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(store) = &mut self.store {
            let r = Record {
                version: 1,
                timer: next.saved(),
                last_seconds: seconds,
                position: pos,
            };
            if let Err(e) = store.save(r) {
                self.status = format!("未保存：{e}");
                return false;
            }
        }
        self.timer = next;
        self.cfg.initial_seconds = seconds;
        self.cfg.position = pos;
        true
    }

    fn phase(&self) -> Phase {
        if self.finished {
            Phase::Idle
        } else {
            self.timer.phase()
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Widget>> = const { RefCell::new(None) };
    // Synthetic clock used only by `self_check`. `None` means the real system
    // clock. This keeps the hidden UI test deterministic without changing
    // `run()`.
    static TEST_CLOCK: Cell<Option<i64>> = const { Cell::new(None) };
    static TEST_STAMP: Cell<Option<crate::scene::Stamp>> = const { Cell::new(None) };
    // Suppresses the error MessageBox while a headless test owns the window.
    static SUPPRESS_UI: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(f: impl FnOnce(&mut Widget) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn invalidate(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, null(), 0);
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

/// [clock, date, small, countdown, button]
fn rebuild_fonts(hwnd: HWND) -> [HFONT; 5] {
    let scale = dpi_of(hwnd);
    let fonts = [
        make_font(scale, 54, FW_SEMIBOLD as i32, "Segoe UI"),
        make_font(scale, 15, FW_NORMAL as i32, "Segoe UI"),
        make_font(scale, 12, FW_NORMAL as i32, "Segoe UI"),
        make_font(scale, 30, FW_SEMIBOLD as i32, "Segoe UI"),
        make_font(scale, 13, FW_NORMAL as i32, "Segoe UI"),
    ];
    render::clear_fonts();
    // Controls may still have the previous HFONT selected. Install replacements
    // before deleting old handles, and preserve slot numbers if one font fails.
    let old = FONTS.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), fonts.to_vec()));
    let control_font = if fonts[4] != 0 {
        fonts[4]
    } else {
        unsafe { GetStockObject(DEFAULT_GUI_FONT) }
    };
    for id in ui::control_ids() {
        unsafe {
            let control = GetDlgItem(hwnd, id);
            if control != 0 {
                SendMessageW(control, WM_SETFONT, control_font as usize, 1);
            }
        }
    }
    for f in old.into_iter().filter(|&f| f != 0) {
        unsafe {
            DeleteObject(f);
        }
    }
    fonts
}

thread_local! {
    static FONTS: RefCell<Vec<HFONT>> = const { RefCell::new(Vec::new()) };
}

fn font(index: usize) -> HFONT {
    FONTS.with(|slot| slot.borrow().get(index).copied().unwrap_or(0))
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(null()) };
    let initial =
        with(|widget| fmt_seconds(widget.cfg.initial_seconds)).unwrap_or_else(|| "300".to_owned());
    let edit = unsafe {
        CreateWindowExW(
            WS_EX_CLIENTEDGE,
            wide("EDIT").as_ptr(),
            wide(&initial).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            10,
            10,
            hwnd,
            ID_EDIT as isize,
            instance,
            null(),
        )
    };
    let start = unsafe {
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("开始").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            0,
            0,
            10,
            10,
            hwnd,
            ID_START as isize,
            instance,
            null(),
        )
    };
    let pause = unsafe {
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("暂停").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
            0,
            10,
            10,
            hwnd,
            ID_PAUSE as isize,
            instance,
            null(),
        )
    };
    let resume = unsafe {
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("恢复").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
            0,
            10,
            10,
            hwnd,
            ID_RESUME as isize,
            instance,
            null(),
        )
    };
    let reset = unsafe {
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("重置").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            0,
            0,
            10,
            10,
            hwnd,
            ID_RESET as isize,
            instance,
            null(),
        )
    };
    for control in [edit, start, pause, resume, reset] {
        if control == 0 {
            return Err(format!("创建控件失败：{}", std::io::Error::last_os_error()));
        }
    }
    ui::create_editor(hwnd)?;
    rebuild_fonts(hwnd);
    sync_controls(hwnd);
    Ok(())
}

fn place(hwnd: HWND, id: i32, x: i32, y: i32, w: i32, h: i32, scale: f32) {
    unsafe {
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
    }
}

fn layout(hwnd: HWND) {
    let scale = dpi_of(hwnd);
    let controls_y = timer_top() + 116;
    place(hwnd, ID_EDIT, PAD, controls_y, 76, 28, scale);
    place(hwnd, ID_START, 110, controls_y, 76, 28, scale);
    place(hwnd, ID_PAUSE, 194, controls_y, 66, 28, scale);
    place(hwnd, ID_RESUME, 268, controls_y, 66, 28, scale);
    place(hwnd, ID_RESET, 342, controls_y, 74, 28, scale);
    ui::layout_editor(hwnd, controls_y + 52, scale);
}

fn sync_controls(hwnd: HWND) {
    let (phase, finished, writable) =
        with(|widget| (widget.phase(), widget.finished, !widget.read_only)).unwrap_or((
            Phase::Idle,
            false,
            false,
        ));
    let enable = |id: i32, on: bool| unsafe {
        let control = GetDlgItem(hwnd, id);
        if control != 0 {
            EnableWindow(control, (on && writable) as i32);
        }
    };
    // A paused countdown must be resumed or reset, never silently replaced by
    // a new "开始" click. Only idle (or just-finished) accepts a new duration.
    enable(ID_EDIT, phase == Phase::Idle);
    enable(ID_START, phase == Phase::Idle);
    enable(ID_PAUSE, phase == Phase::Running);
    enable(ID_RESUME, phase == Phase::Paused);
    // After completion the countdown is already idle, but "重置" remains the
    // explicit way to dismiss the in-window completion banner.
    enable(ID_RESET, finished || phase != Phase::Idle);
}

fn read_seconds(hwnd: HWND) -> Result<f64, String> {
    unsafe {
        let control = GetDlgItem(hwnd, ID_EDIT);
        if control == 0 {
            return Err("秒数输入框不存在".to_owned());
        }
        let len = GetWindowTextLengthW(control);
        if len <= 0 {
            return Err("请输入 1 到 86400 之间的秒数".to_owned());
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
        let text = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
        match text.trim().parse::<f64>() {
            Ok(value) if value.is_finite() => Ok(value),
            _ => Err("秒数必须是有限数字".to_owned()),
        }
    }
}

fn fmt_seconds(value: f64) -> String {
    format!("{value:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn start_clicked(hwnd: HWND) {
    let seconds = match read_seconds(hwnd) {
        Ok(value) => value,
        Err(error) => {
            with(|widget| widget.status = format!("{error}。"));
            invalidate(hwnd);
            return;
        }
    };
    let now = now_unix_ms();
    let started = with(|w| {
        if w.phase() != Phase::Idle {
            return false;
        }
        let mut timer = w.timer.clone();
        let used = timer.start(seconds, now);
        if !w.commit(timer, used, w.cfg.position) {
            return false;
        }
        w.finished = false;
        w.retry_expiry = None;
        w.status = format!("已开始 {} 秒倒计时。", fmt_seconds(used));
        true
    });
    if started == Some(true) {
        unsafe {
            SetWindowTextW(hwnd, wide(TITLE).as_ptr());
        }
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn pause_clicked(hwnd: HWND) {
    let now = now_unix_ms();
    if with(|w| w.timer.phase() == Phase::Running && w.timer.remaining_ms(now) == 0) == Some(true) {
        tick(hwnd);
        return;
    }
    with(|w| {
        if w.timer.phase() == Phase::Running {
            let mut timer = w.timer.clone();
            timer.pause(now);
            if w.commit(timer, w.cfg.initial_seconds, w.cfg.position) {
                w.status = format!(
                    "已暂停，剩余 {}。",
                    format_duration_ms(w.timer.remaining_ms(now))
                );
            }
        }
    });
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn resume_clicked(hwnd: HWND) {
    let now = now_unix_ms();
    let resumed = with(|widget| {
        // The button resumes the exact frozen remainder; `resume` is kept as
        // the source-faithful API but would round sub-second pauses up to 1 s.
        let mut next = widget.timer.clone();
        if next.unpause(now) && widget.commit(next, widget.cfg.initial_seconds, widget.cfg.position)
        {
            widget.status = "已恢复倒计时。".to_owned();
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    if resumed {
        unsafe {
            SetWindowTextW(hwnd, wide(TITLE).as_ptr());
        }
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

fn reset_clicked(hwnd: HWND) {
    let cleared = with(|widget| {
        if !widget.commit(
            TimerState::new(),
            widget.cfg.initial_seconds,
            widget.cfg.position,
        ) {
            return false;
        }
        widget.finished = false;
        widget.retry_expiry = None;
        widget.status = "已重置倒计时。".to_owned();
        true
    });
    if cleared == Some(true) {
        unsafe {
            SetWindowTextW(hwnd, wide(TITLE).as_ptr());
        }
    }
    sync_controls(hwnd);
    invalidate(hwnd);
}

struct Snapshot {
    section: String,
    countdown: String,
    status: String,
    finished: bool,
    phase: Phase,
}

fn snapshot() -> Snapshot {
    let now = now_unix_ms();
    with(|widget| {
        let phase = widget.phase();
        let section = if widget.finished {
            "倒计时结束".to_owned()
        } else {
            match phase {
                Phase::Running => "倒计时".to_owned(),
                Phase::Paused => "已暂停".to_owned(),
                Phase::Idle => "倒计时".to_owned(),
            }
        };
        let countdown = if widget.finished || phase == Phase::Idle {
            "--:--:--".to_owned()
        } else {
            format_duration_ms(widget.timer.remaining_ms(now))
        };
        Snapshot {
            section,
            countdown,
            status: widget.status.clone(),
            finished: widget.finished,
            phase,
        }
    })
    .unwrap_or(Snapshot {
        section: "倒计时".to_owned(),
        countdown: "--:--:--".to_owned(),
        status: String::new(),
        finished: false,
        phase: Phase::Idle,
    })
}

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
    DrawTextW(dc, wide(value).as_ptr(), -1, &mut rect, DT_NOPREFIX | flags);
    if old != 0 {
        SelectObject(dc, old);
    }
}

/// Renders the client area into `dc`. Used by both `WM_PAINT` and
/// `WM_PRINTCLIENT`; the latter lets `self_check` inspect pixels without
/// showing the window.
unsafe fn paint_into(hwnd: HWND, dc: HDC) {
    if dc == 0 {
        return;
    }
    {
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let (w, h) = (client.right, client.bottom);

        // Double buffer: the whole frame is composed before it reaches the screen.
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
        let background = GetSysColorBrush(COLOR_WINDOW);
        if !harbor_widget_style::native::paint(hwnd, hwnd, target) {
            FillRect(target, &client, background);
        }

        let scale = dpi_of(hwnd);
        let snap = snapshot();
        let [width, height] = base_size();
        let palette = harbor_widget_style::native::palette(hwnd);
        let ink = palette.map_or_else(|| GetSysColor(COLOR_WINDOWTEXT), |p| p.text);
        let muted = palette.map_or_else(|| GetSysColor(COLOR_GRAYTEXT), |p| p.muted);
        let accent = palette.map_or_else(|| GetSysColor(COLOR_HIGHLIGHT), |p| p.highlight);
        let accent_text =
            palette.map_or_else(|| GetSysColor(COLOR_HIGHLIGHTTEXT), |p| p.highlight_text);

        let label =
            |slot: usize, color: u32, value: &str, x: i32, y: i32, cw: i32, ch: i32, flags: u32| {
                let area = TextBox {
                    x: px(x, scale),
                    y: px(y, scale),
                    w: px(cw, scale),
                    h: px(ch, scale),
                };
                draw_text(target, font(slot), color, value, area, flags);
            };

        render::clock(target, hwnd, scale);
        let top = timer_top() + 18;
        let section_color = if snap.finished {
            accent
        } else if snap.phase == Phase::Paused {
            muted
        } else {
            ink
        };
        label(
            2,
            section_color,
            &snap.section,
            PAD,
            top,
            220,
            18,
            DT_SINGLELINE,
        );

        if snap.finished {
            // In-window banner. This is the entire completion signal: no toast,
            // no balloon, no MessageBox, no foreground change, no sound.
            let banner = CreateSolidBrush(accent);
            if banner != 0 {
                let rect = RECT {
                    left: px(PAD, scale),
                    top: px(top + 22, scale),
                    right: px(width - PAD, scale),
                    bottom: px(top + 72, scale),
                };
                FillRect(target, &rect, banner);
                DeleteObject(banner as HGDIOBJ);
            }
            label(
                3,
                accent_text,
                "倒计时结束",
                PAD,
                top + 22,
                width - PAD * 2,
                50,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
        } else {
            let countdown_color = match snap.phase {
                Phase::Running => ink,
                Phase::Paused => accent,
                Phase::Idle => muted,
            };
            label(
                3,
                countdown_color,
                &snap.countdown,
                0,
                top + 22,
                width,
                50,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER,
            );
        }

        let status_top = height - 37;
        label(
            2,
            muted,
            &snap.status,
            PAD,
            status_top,
            width - PAD * 2,
            38,
            DT_WORDBREAK | DT_END_ELLIPSIS,
        );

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
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        if dc == 0 {
            return;
        }
        paint_into(hwnd, dc);
        EndPaint(hwnd, &ps);
    }
}

fn tick(hwnd: HWND) {
    let now = now_unix_ms();
    let (finished_now, repaint) = with(|w| {
        let mut next = w.timer.clone();
        let mut finished = false;
        if next.poll(now)
            && w.retry_expiry
                .is_none_or(|at| std::time::Instant::now() >= at)
        {
            // Disarm on disk before showing the event, including the first tick after restart/resume.
            if w.commit(next, w.cfg.initial_seconds, w.cfg.position) {
                w.finished = true;
                w.status = DONE_STATUS.to_owned();
                w.retry_expiry = None;
                finished = true;
            } else {
                w.retry_expiry =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
            }
        }
        let displayed = (
            now.div_euclid(1000),
            w.timer.remaining_ms(now).saturating_add(999) / 1000,
        );
        (
            finished,
            w.shown_seconds.replace(displayed) != Some(displayed),
        )
    })
    .unwrap_or_default();
    if finished_now {
        // Title changes are not an activation request. No focus call here.
        unsafe {
            SetWindowTextW(hwnd, wide(TITLE_DONE).as_ptr());
        }
        sync_controls(hwnd);
    }
    if finished_now || repaint {
        invalidate(hwnd);
    }
}

fn timer_top() -> i32 {
    with(|w| w.appearance.clock_size()[1] + 28).unwrap_or(218)
}
fn remember_position(hwnd: HWND) {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 } {
        return;
    }
    let position = Some((r.left.clamp(-32768, 32767), r.top.clamp(-32768, 32767)));
    let next = with(|w| {
        let mut p = w.appearance.clone();
        p.active_mut().position = position;
        p
    });
    if let Some(next) = next {
        let _ = ui::commit_appearance(hwnd, next, false);
    }
    // Keep the S36 fallback position, without making appearance authoritative for timers.
    with(|w| {
        if w.store.is_some() && w.cfg.position != position {
            w.commit(w.timer.clone(), w.cfg.initial_seconds, position);
        }
    });
}
fn sync_layout_menu(hwnd: HWND) {
    ui::sync_menu(hwnd);
}
fn apply_scale(hwnd: HWND, anchor: Option<(i32, i32)>, dpi: u32) {
    let p = Prefs {
        scale: 100,
        locked: with(|w| w.appearance.active().locked).unwrap_or(false),
    };
    if let Err(e) = frame::rescale(hwnd, base_size(), p, anchor, dpi) {
        with(|w| w.status = e);
    }
    rebuild_fonts(hwnd);
    layout(hwnd);
    invalidate(hwnd);
}
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(result) = harbor_widget_style::native::runtime::dispatch(hwnd, msg, wp, lp) {
        return result;
    }
    if matches!(
        msg,
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_SYSCOMMAND | WM_MOVING
    ) && with(|s| s.appearance.active().locked) == Some(true)
    {
        if let Some(result) = frame::locked_move(hwnd, msg, wp, lp) {
            return result;
        }
    }
    match msg {
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                report(&error);
                return -1;
            }
            layout(hwnd);
            let refresh = with(|widget| widget.cfg.refresh_ms).unwrap_or(250);
            unsafe {
                if SetTimer(hwnd, TIMER_ID, refresh, None) == 0 {
                    return -1;
                }
            }
            invalidate(hwnd);
            0
        }
        WM_SIZE => {
            layout(hwnd);
            invalidate(hwnd);
            0
        }
        WM_DPICHANGED => {
            let anchor = if lp != 0 {
                let r = &*(lp as *const RECT);
                Some((r.left, r.top))
            } else {
                None
            };
            apply_scale(hwnd, anchor, (wp as u32 & 0xffff).max(48));
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            if msg == WM_DISPLAYCHANGE || wp == SPI_SETWORKAREA as usize =>
        {
            apply_scale(hwnd, None, GetDpiForWindow(hwnd));
            0
        }
        WM_TIMECHANGE => {
            tick(hwnd);
            invalidate(hwnd);
            0
        }
        host::SUSPEND => {
            remember_position(hwnd);
            DestroyWindow(hwnd);
            0
        }
        WM_INITMENUPOPUP => {
            sync_layout_menu(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_ID => {
            tick(hwnd);
            0
        }
        WM_POWERBROADCAST if matches!(wp as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
            tick(hwnd);
            1
        }
        WM_EXITSIZEMOVE => {
            remember_position(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            if ui::command(hwnd, id, lp) {
                return 0;
            }
            let code = ((wp >> 16) & 0xffff) as u32;
            if code == BN_CLICKED && unsafe { IsWindowEnabled(GetDlgItem(hwnd, id)) } != 0 {
                match id {
                    ID_START => start_clicked(hwnd),
                    ID_PAUSE => pause_clicked(hwnd),
                    ID_RESUME => resume_clicked(hwnd),
                    ID_RESET => reset_clicked(hwnd),
                    _ => {}
                }
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hwnd);
            0
        }
        // Lets the headless self-check render the real client area into a
        // memory DC without showing the window.
        WM_PRINTCLIENT => {
            paint_into(hwnd, wp as HDC);
            0
        }
        WM_CLOSE => {
            if let Err(e) = host::close_current() {
                with(|w| w.status = e);
                invalidate(hwnd);
                return 0;
            }
            let minimized = unsafe { IsIconic(hwnd) != 0 };
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            if !minimized {
                remember_position(hwnd);
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                PostQuitMessage(0);
            }
            drop_state();
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn register() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide(CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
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
    let (client_w, client_h, margin, configured_pos) = with(|widget| {
        (
            base_size_value(widget)[0],
            base_size_value(widget)[1],
            widget.cfg.margin,
            widget.cfg.position,
        )
    })
    .unwrap_or((460, 360, 24, None));

    unsafe {
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        // No WS_EX_TOOLWINDOW: a standalone run keeps a taskbar entry so the
        // window can be found again. Launch still uses SW_SHOWNOACTIVATE.
        let ex_style = WS_EX_CONTROLPARENT;
        let dpi = GetDpiForSystem().max(96);
        let prefs = Prefs {
            scale: 100,
            locked: with(|w| w.appearance.active().locked).unwrap_or(false),
        };
        let area = frame::work_area(configured_pos)?;
        let rect = frame::placement(
            [client_w, client_h],
            prefs,
            dpi,
            style,
            ex_style,
            area,
            configured_pos,
            margin,
        )?;
        let menu = ui::menu()?;
        let hwnd = CreateWindowExW(
            ex_style,
            wide(CLASS).as_ptr(),
            wide(TITLE).as_ptr(),
            style,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd == 0 {
            let e = std::io::Error::last_os_error();
            DestroyMenu(menu);
            return Err(format!("创建窗口失败：{e}"));
        }
        sync_layout_menu(hwnd);
        render::apply_material(hwnd);
        let actual = GetDpiForWindow(hwnd);
        if actual != 0 && actual != dpi {
            apply_scale(hwnd, configured_pos, actual);
        }

        if let Some(identity) = with(|w| w.style_identity.clone()).flatten() {
            let seed = with(|w| {
                let p = w.appearance.active();
                harbor_widget_style::runtime::Seed {
                    layout: Prefs {
                        locked: p.locked,
                        scale: p.scale,
                    },
                    appearance: harbor_widget_style::Appearance {
                        material: match p.material {
                            Material::None => harbor_widget_style::Material::None,
                            Material::Liquid => harbor_widget_style::Material::LiquidGlass,
                            Material::Frosted => harbor_widget_style::Material::FrostedGlass,
                        },
                        text_color: p.rgb(),
                        ..Default::default()
                    },
                }
            })
            .unwrap_or_default();
            if let Err(error) = harbor_widget_style::native::runtime::attach(
                hwnd,
                identity,
                seed,
                harbor_widget_style::native::runtime::Consumer {
                    layout: apply_unified_layout,
                    paint: harbor_widget_style::native::runtime::PaintMode::Content,
                },
            ) {
                DestroyWindow(hwnd);
                return Err(error);
            }
        }
        if visible {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }
        Ok(hwnd)
    }
}

fn apply_unified_layout(hwnd: HWND, next: Prefs) -> Result<(), String> {
    let changed = with(|w| {
        let old = w.appearance.active().scale;
        let p = w.appearance.active_mut();
        p.locked = next.locked;
        p.scale = next.scale;
        old != next.scale
    })
    .ok_or("时钟统一样式状态已退出")?;
    if changed {
        frame::rescale(
            hwnd,
            base_size(),
            Prefs {
                scale: 100,
                locked: next.locked,
            },
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
    }
    rebuild_fonts(hwnd);
    layout(hwnd);
    sync_layout_menu(hwnd);
    invalidate(hwnd);
    Ok(())
}

fn base_size_value(w: &Widget) -> [i32; 2] {
    w.appearance.client_size([w.cfg.client_w, w.cfg.client_h])
}
fn drop_state() {
    render::clear_fonts();
    STATE.with(|state| {
        state.borrow_mut().take();
    });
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

pub fn run(cfg: Config) -> Result<(), String> {
    run_mode(cfg, false)
}
pub fn run_restored(cfg: Config) -> Result<(), String> {
    run_mode(cfg, true)
}
fn run_mode(cfg: Config, restore: bool) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let dir = store::directory()?;
    let _owner = match acquire(&dir, "clock-widget.instance.lock", CLASS)? {
        Instance::Existing => return Ok(()),
        Instance::Owner(f) => f,
    };
    if restore { host::run_restored(cfg, &dir, true) } else { host::run(cfg, &dir, true) }
}
fn run_window(
    cfg: Config,
    dir: &std::path::Path,
    visible: bool,
    ready: impl FnOnce(HWND),
) -> Result<(), String> {
    STATE.with(|s| *s.borrow_mut() = Some(Widget::new(cfg).load(dir)));
    if host::readonly() {
        with(|w| w.status = "实例目录只读：未来版本或损坏记录已保留。".into());
    }
    let hwnd = match build(visible) {
        Ok(h) => h,
        Err(e) => {
            drop_state();
            return Err(e);
        }
    };
    ready(hwnd);
    tick(hwnd);
    let result = unsafe {
        let mut msg: MSG = zeroed();
        loop {
            let n = GetMessageW(&mut msg, 0, 0, 0);
            if n == -1 {
                break Err(std::io::Error::last_os_error().to_string());
            }
            if n == 0 {
                break Ok(());
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    };
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    drop_state();
    result
}
fn report(error: &str) {
    if SUPPRESS_UI.with(|flag| flag.get()) {
        return;
    }
    unsafe {
        MessageBoxW(
            0,
            wide(error).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

mod check;
pub(super) use check::{restart_check, self_check};

mod host;
mod render;
mod ui;
