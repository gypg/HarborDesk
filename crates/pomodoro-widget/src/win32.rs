//! Native accessible Win32 UI, profile lock, and persistence orchestration.

use crate::{
    control_ids as ids,
    model::{Phase, Settings, Status, Timer, Transition},
    store::{self, Store},
};
use harbor_widget_layout::{
    instance::{acquire, Instance},
    native::{self, ControlFonts, FontRole},
    Kind, PositionStore, Prefs, Store as LayoutStore,
};
use std::{cell::RefCell, mem::zeroed, ptr::null};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64},
        SystemServices::{SS_LEFT, SS_NOPREFIX},
    },
    UI::{
        Controls::{BST_CHECKED, BST_UNCHECKED},
        HiDpi::{
            AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow,
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{EnableWindow, GetFocus},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "HarborDesk.Pomodoro.v1";
const TITLE: &str = "HarborDesk · 番茄钟";
const TIMER_ID: usize = 1;
const REFRESH_MS: u32 = 200;
const BASE: [i32; 2] = [600, 450];
const REMAINING_ROW: (i32, i32, i32, i32) = (28, 80, 520, 76);
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const EN_KILLFOCUS: u32 = 0x0200;
const WM_SETTEXT: u32 = 0x000c;

#[derive(Clone, Copy, Debug)]
struct ClockSample {
    wall_ms: i64,
    monotonic_ms: i64,
}

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TEST_CLOCK: std::cell::Cell<Option<ClockSample>> = const { std::cell::Cell::new(None) };
}

struct Widget {
    style_identity: Option<harbor_widget_style::runtime::Identity>,
    timer: Timer,
    store: Option<Store>,
    layout: Option<LayoutStore>,
    position: Option<PositionStore>,
    last_origin: Option<(i32, i32)>,
    position_writes_enabled: bool,
    prefs: Prefs,
    fonts: Option<ControlFonts>,
    font_scale: Option<f32>,
    last_render: Option<RenderState>,
    notice: String,
    post_quit: bool,
}

impl Widget {
    fn open() -> Result<Self, String> {
        let data_dir = store::data_directory()?;
        let sample = now();
        let (timer, store, mut notice) = match Store::open(&data_dir) {
            Ok(mut store) => {
                let (timer, transition) =
                    Timer::restore(&store.record, sample.wall_ms, sample.monotonic_ms)?;
                let notice = transition.map_or_else(String::new, transition_notice);
                if transition.is_some() {
                    let record = timer.clone().snapshot(sample.wall_ms, sample.monotonic_ms);
                    if let Err(error) = store.save(record) {
                        (timer, None, format!("番茄钟记录只读：{error}"))
                    } else {
                        (timer, Some(store), notice)
                    }
                } else {
                    (timer, Some(store), notice)
                }
            }
            Err(error) => (
                Timer::default(),
                None,
                format!("番茄钟记录只读：{error}；原文件保持不变。"),
            ),
        };
        let (layout, prefs) = match LayoutStore::open(Kind::Pomodoro) {
            Ok(layout) => {
                let prefs = layout.prefs();
                (Some(layout), prefs)
            }
            Err(error) => {
                append_notice(&mut notice, format!("组件缩放/锁定只读：{error}"));
                (None, Prefs::default())
            }
        };
        let position = match PositionStore::open_in(&data_dir) {
            Ok(position) => Some(position),
            Err(error) => {
                append_notice(&mut notice, format!("窗口位置只读：{error}"));
                None
            }
        };
        Ok(Self {
            style_identity: Some(harbor_widget_style::runtime::Identity::new(
                &data_dir,
                harbor_widget_style::Kind::Pomodoro,
                "primary",
            )?),
            timer,
            store,
            layout,
            position,
            last_origin: None,
            position_writes_enabled: false,
            prefs,
            fonts: None,
            font_scale: None,
            last_render: None,
            notice,
            post_quit: true,
        })
    }

    fn for_self_check() -> Self {
        Self {
            style_identity: None,
            timer: Timer::new(Settings {
                focus_minutes: 1,
                short_break_minutes: 1,
                long_break_minutes: 1,
                rounds: 2,
                auto_start: true,
            }),
            store: None,
            layout: None,
            position: None,
            last_origin: None,
            position_writes_enabled: false,
            prefs: Prefs::default(),
            fonts: None,
            font_scale: None,
            last_render: None,
            notice: String::new(),
            post_quit: false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RenderState {
    phase: Phase,
    round: u32,
    completed: u32,
    settings: Settings,
    remaining_seconds: i64,
    status: Status,
    notice: String,
    writable: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RenderPlan {
    full: bool,
    remaining: bool,
}

fn render_plan(previous: Option<&RenderState>, next: &RenderState) -> Option<RenderPlan> {
    let Some(previous) = previous else {
        return Some(RenderPlan {
            full: true,
            remaining: true,
        });
    };
    let remaining = previous.remaining_seconds != next.remaining_seconds;
    let full = previous.phase != next.phase
        || previous.round != next.round
        || previous.completed != next.completed
        || previous.settings != next.settings
        || previous.status != next.status
        || previous.notice != next.notice
        || previous.writable != next.writable;
    (full || remaining).then_some(RenderPlan { full, remaining })
}

fn append_notice(target: &mut String, value: String) {
    if !target.is_empty() {
        target.push_str("　·　");
    }
    target.push_str(&value);
}

fn transition_notice(transition: Transition) -> String {
    let ending = match transition.finished {
        Phase::Focus => "专注结束",
        Phase::ShortBreak | Phase::LongBreak => "休息结束",
    };
    format!("{ending}，下一阶段：{}。", transition.next.next_name())
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Focus => "专注",
        Phase::ShortBreak => "短休",
        Phase::LongBreak => "长休",
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn now() -> ClockSample {
    if let Some(sample) = TEST_CLOCK.with(std::cell::Cell::get) {
        return sample;
    }
    let mut filetime: FILETIME = unsafe { zeroed() };
    unsafe { GetSystemTimeAsFileTime(&mut filetime) };
    let ticks = (u64::from(filetime.dwHighDateTime) << 32) | u64::from(filetime.dwLowDateTime);
    ClockSample {
        wall_ms: ((i128::from(ticks) - 116_444_736_000_000_000i128) / 10_000) as i64,
        monotonic_ms: unsafe { GetTickCount64() }.min(i64::MAX as u64) as i64,
    }
}

fn id(value: u32) -> i32 {
    value as i32
}

fn send_text(hwnd: HWND, value: &str) {
    let value = wide(value);
    unsafe { SendMessageW(hwnd, WM_SETTEXT, 0, value.as_ptr() as LPARAM) };
}

fn text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut value = vec![0u16; length + 2];
    let copied = unsafe { GetWindowTextW(hwnd, value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..copied.max(0) as usize])
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    control_id: u32,
    style: u32,
    ex_style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            caption.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            parent,
            control_id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        Err(format!(
            "创建番茄钟原生控件 {control_id} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(hwnd)
    }
}

fn add_static(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "STATIC",
        caption,
        control_id,
        (SS_LEFT | SS_NOPREFIX) as u32,
        0,
    )
}

fn add_button(
    parent: HWND,
    caption: &str,
    control_id: u32,
    button_style: i32,
) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        caption,
        control_id,
        (button_style | BS_NOTIFY) as u32 | WS_TABSTOP,
        0,
    )
}

fn add_edit(parent: HWND, caption: &str, control_id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "EDIT",
        caption,
        control_id,
        ES_NUMBER as u32 | ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
    )
}

fn place(hwnd: HWND, control_id: u32, x: i32, y: i32, width: i32, height: i32, scale: f32) {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if control == 0 {
        return;
    }
    unsafe {
        SetWindowPos(
            control,
            0,
            (x as f32 * scale).round() as i32,
            (y as f32 * scale).round() as i32,
            ((width as f32 * scale).round() as i32).max(1),
            ((height as f32 * scale).round() as i32).max(1),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

fn apply_fonts(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    let changed = with_widget(|widget| {
        widget
            .font_scale
            .is_none_or(|old| (old - scale).abs() >= f32::EPSILON)
    })
    .unwrap_or(true);
    if !changed {
        return;
    }
    let fonts = ControlFonts::new(scale);
    for control_id in ids::ALL {
        let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
        if control == 0 {
            continue;
        }
        let role = match control_id {
            ids::ID_REMAINING => FontRole::Heading,
            ids::ID_PHASE | ids::ID_COMPLETED => FontRole::Day,
            ids::ID_NOTICE | ids::ID_KEY_HINT | ids::ID_ROUND => FontRole::Caption,
            _ => FontRole::Body,
        };
        fonts.apply(control, role);
    }
    let previous = with_widget(|widget| {
        widget.font_scale = Some(scale);
        widget.fonts.replace(fonts)
    })
    .flatten();
    drop(previous);
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    add_static(hwnd, "专注", ids::ID_PHASE)?;
    add_static(hwnd, "第 1 / 4 轮", ids::ID_ROUND)?;
    add_static(hwnd, "已完成专注：0", ids::ID_COMPLETED)?;
    add_static(hwnd, "25:00", ids::ID_REMAINING)?;

    add_static(hwnd, "专注时长（分钟）", ids::ID_LABEL_FOCUS)?;
    add_edit(hwnd, "25", ids::ID_FOCUS_MINUTES)?;
    add_static(hwnd, "短休（分钟）", ids::ID_LABEL_SHORT_BREAK)?;
    add_edit(hwnd, "5", ids::ID_SHORT_BREAK_MINUTES)?;
    add_static(hwnd, "长休（分钟）", ids::ID_LABEL_LONG_BREAK)?;
    add_edit(hwnd, "15", ids::ID_LONG_BREAK_MINUTES)?;
    add_static(hwnd, "专注轮数（2–8）", ids::ID_LABEL_ROUNDS)?;
    add_edit(hwnd, "4", ids::ID_ROUNDS)?;
    add_button(
        hwnd,
        "自动开始下一阶段",
        ids::ID_AUTO_START,
        BS_AUTOCHECKBOX,
    )?;
    add_button(hwnd, "开始", ids::ID_START_PAUSE, BS_DEFPUSHBUTTON)?;
    add_button(hwnd, "跳过阶段", ids::ID_SKIP, BS_PUSHBUTTON)?;
    add_button(hwnd, "重置当前", ids::ID_RESET_CURRENT, BS_PUSHBUTTON)?;
    add_button(hwnd, "重置全部", ids::ID_RESET_ALL, BS_PUSHBUTTON)?;
    add_static(hwnd, "", ids::ID_NOTICE)?;
    add_static(
        hwnd,
        "Tab 移动焦点；Enter 开始/暂停；Space 切换选项。",
        ids::ID_KEY_HINT,
    )?;
    apply_fonts(hwnd);
    render(hwnd);
    Ok(())
}

fn layout_controls(hwnd: HWND) {
    let scale = native::client_scale(hwnd, BASE);
    place(hwnd, ids::ID_PHASE, 28, 20, 300, 34, scale);
    place(hwnd, ids::ID_ROUND, 348, 22, 215, 26, scale);
    place(hwnd, ids::ID_COMPLETED, 348, 52, 215, 24, scale);
    // Keep the Day title row and the Heading countdown row separate at the
    // smallest supported scale.  At 75% the old y=66 row overlapped 4203.
    place(
        hwnd,
        ids::ID_REMAINING,
        REMAINING_ROW.0,
        REMAINING_ROW.1,
        REMAINING_ROW.2,
        REMAINING_ROW.3,
        scale,
    );
    place(hwnd, ids::ID_START_PAUSE, 28, 166, 116, 34, scale);
    place(hwnd, ids::ID_SKIP, 156, 166, 104, 34, scale);
    place(hwnd, ids::ID_RESET_CURRENT, 272, 166, 116, 34, scale);
    place(hwnd, ids::ID_RESET_ALL, 400, 166, 120, 34, scale);
    place(hwnd, ids::ID_LABEL_FOCUS, 28, 230, 144, 26, scale);
    place(hwnd, ids::ID_FOCUS_MINUTES, 178, 226, 88, 30, scale);
    place(hwnd, ids::ID_LABEL_SHORT_BREAK, 310, 230, 136, 26, scale);
    place(hwnd, ids::ID_SHORT_BREAK_MINUTES, 452, 226, 88, 30, scale);
    place(hwnd, ids::ID_LABEL_LONG_BREAK, 28, 276, 144, 26, scale);
    place(hwnd, ids::ID_LONG_BREAK_MINUTES, 178, 272, 88, 30, scale);
    place(hwnd, ids::ID_LABEL_ROUNDS, 310, 276, 136, 26, scale);
    place(hwnd, ids::ID_ROUNDS, 452, 272, 88, 30, scale);
    place(hwnd, ids::ID_AUTO_START, 28, 322, 250, 28, scale);
    place(hwnd, ids::ID_NOTICE, 28, 360, 544, 42, scale);
    place(hwnd, ids::ID_KEY_HINT, 28, 414, 544, 24, scale);
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WIDGET.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn set_caption(hwnd: HWND, control_id: u32, value: &str) {
    send_text(unsafe { GetDlgItem(hwnd, id(control_id)) }, value);
}

fn format_remaining_seconds(seconds: i64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn write_edit_if_unfocused(hwnd: HWND, control_id: u32, value: u32) {
    let edit = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if edit == 0 || unsafe { GetFocus() } == edit {
        return;
    }
    send_text(edit, &value.to_string());
}

fn render(hwnd: HWND) {
    let sample = now();
    let Some((view, plan)) = with_widget(|widget| {
        let timer = &mut widget.timer;
        let settings = timer.settings();
        let remain = timer.remaining_ms(sample.monotonic_ms);
        let status = timer.status();
        let view = RenderState {
            phase: timer.phase(),
            round: timer.round(),
            completed: timer.completed_focus(),
            settings,
            remaining_seconds: (remain.max(0) + 999) / 1000,
            status,
            notice: widget.notice.clone(),
            writable: widget.store.is_some(),
        };
        let plan = render_plan(widget.last_render.as_ref(), &view);
        widget.last_render = Some(view.clone());
        (view, plan)
    }) else {
        return;
    };
    let Some(plan) = plan else {
        return;
    };
    if plan.full {
        let phase_label = match view.phase {
            Phase::Focus => "专注",
            Phase::ShortBreak => "短休",
            Phase::LongBreak => "长休",
        };
        set_caption(hwnd, ids::ID_PHASE, phase_label);
        set_caption(
            hwnd,
            ids::ID_ROUND,
            &format!("第 {} / {} 轮", view.round, view.settings.rounds),
        );
        set_caption(
            hwnd,
            ids::ID_COMPLETED,
            &format!("已完成专注：{}", view.completed),
        );
        set_caption(hwnd, ids::ID_NOTICE, &view.notice);
        write_edit_if_unfocused(hwnd, ids::ID_FOCUS_MINUTES, view.settings.focus_minutes);
        write_edit_if_unfocused(
            hwnd,
            ids::ID_SHORT_BREAK_MINUTES,
            view.settings.short_break_minutes,
        );
        write_edit_if_unfocused(
            hwnd,
            ids::ID_LONG_BREAK_MINUTES,
            view.settings.long_break_minutes,
        );
        write_edit_if_unfocused(hwnd, ids::ID_ROUNDS, view.settings.rounds);
        unsafe {
            SendDlgItemMessageW(
                hwnd,
                id(ids::ID_AUTO_START),
                BM_SETCHECK,
                if view.settings.auto_start {
                    BST_CHECKED as usize
                } else {
                    BST_UNCHECKED as usize
                },
                0,
            );
            let action = GetDlgItem(hwnd, id(ids::ID_START_PAUSE));
            let label = match view.status {
                Status::Running => "暂停",
                Status::Paused => "恢复",
                Status::Idle => "开始",
            };
            let label = wide(label);
            SetWindowTextW(action, label.as_ptr());
            for control_id in [
                ids::ID_AUTO_START,
                ids::ID_START_PAUSE,
                ids::ID_SKIP,
                ids::ID_RESET_CURRENT,
                ids::ID_RESET_ALL,
                ids::ID_FOCUS_MINUTES,
                ids::ID_SHORT_BREAK_MINUTES,
                ids::ID_LONG_BREAK_MINUTES,
                ids::ID_ROUNDS,
            ] {
                EnableWindow(GetDlgItem(hwnd, id(control_id)), view.writable as i32);
            }
            InvalidateRect(hwnd, null(), 1);
        }
    }
    if plan.remaining {
        set_caption(
            hwnd,
            ids::ID_REMAINING,
            &format_remaining_seconds(view.remaining_seconds),
        );
    }
}

fn persist(hwnd: HWND) {
    let sample = now();
    with_widget(|widget| {
        let Some(store) = &mut widget.store else {
            return;
        };
        let snapshot = widget.timer.snapshot(sample.wall_ms, sample.monotonic_ms);
        if let Err(error) = store.save(snapshot) {
            widget.notice = format!("番茄钟记录只读：{error}；原记录保持不变。操作已停用。");
            widget.store = None;
        }
    });
    render(hwnd);
}

fn tick(hwnd: HWND) {
    let sample = now();
    let transition = with_widget(|widget| widget.timer.advance(sample.monotonic_ms)).flatten();
    if let Some(transition) = transition {
        with_widget(|widget| widget.notice = transition_notice(transition));
        persist(hwnd);
    } else {
        render(hwnd);
    }
}

fn command_action(hwnd: HWND, action: u32) {
    let sample = now();
    let natural = with_widget(|widget| widget.timer.advance(sample.monotonic_ms)).flatten();
    if let Some(transition) = natural {
        with_widget(|widget| widget.notice = transition_notice(transition));
        persist(hwnd);
        return;
    }
    let transition = with_widget(|widget| {
        if widget.store.is_none() && widget.post_quit {
            widget.notice = "番茄钟记录只读，计时操作已停用。".into();
            return None;
        }
        match action {
            ids::ID_START_PAUSE => {
                widget.timer.start_pause(sample.monotonic_ms);
                widget.notice.clear();
                None
            }
            ids::ID_SKIP => {
                let transition = widget.timer.skip(sample.monotonic_ms);
                widget.notice = format!("已跳过{}。", phase_label(transition.finished));
                Some(transition)
            }
            ids::ID_RESET_CURRENT => {
                widget.timer.reset_current(sample.monotonic_ms);
                widget.notice.clear();
                None
            }
            ids::ID_RESET_ALL => {
                widget.timer.reset_all(sample.monotonic_ms);
                widget.notice.clear();
                None
            }
            _ => return None,
        }
    });
    if action == ids::ID_SKIP {
        let _ = transition;
    }
    persist(hwnd);
}

fn read_uint(hwnd: HWND, control_id: u32) -> Option<u32> {
    let mut translated = 0;
    let value = unsafe { GetDlgItemInt(hwnd, id(control_id), &mut translated, 0) };
    (translated != 0).then_some(value)
}

fn update_settings(hwnd: HWND) {
    let values = (
        read_uint(hwnd, ids::ID_FOCUS_MINUTES),
        read_uint(hwnd, ids::ID_SHORT_BREAK_MINUTES),
        read_uint(hwnd, ids::ID_LONG_BREAK_MINUTES),
        read_uint(hwnd, ids::ID_ROUNDS),
        unsafe { SendDlgItemMessageW(hwnd, id(ids::ID_AUTO_START), BM_GETCHECK, 0, 0) }
            == BST_CHECKED as LRESULT,
    );
    let settings = match values {
        (
            Some(focus_minutes),
            Some(short_break_minutes),
            Some(long_break_minutes),
            Some(rounds),
            auto_start,
        ) => Settings {
            focus_minutes,
            short_break_minutes,
            long_break_minutes,
            rounds,
            auto_start,
        },
        _ => {
            with_widget(|widget| widget.notice = "请输入有效的正整数设置。".into());
            render(hwnd);
            return;
        }
    };
    if let Err(error) = settings.validate() {
        with_widget(|widget| widget.notice = format!("{error}，设置未保存。"));
        render(hwnd);
        return;
    }

    let sample = now();
    let transition = with_widget(|widget| widget.timer.advance(sample.monotonic_ms)).flatten();
    if let Some(transition) = transition {
        with_widget(|widget| widget.notice = transition_notice(transition));
        persist(hwnd);
        render(hwnd);
        return;
    }
    let configured = with_widget(|widget| {
        if widget.store.is_none() && widget.post_quit {
            widget.notice = "番茄钟记录只读，设置已停用。".into();
            return false;
        }
        let previous = widget.timer.settings();
        if previous == settings {
            return true;
        }
        match widget.timer.configure(settings, sample.monotonic_ms) {
            Ok(()) => {
                widget.notice.clear();
                true
            }
            Err(error) => {
                widget.notice = error;
                false
            }
        }
    })
    .unwrap_or(false);
    if configured {
        persist(hwnd);
    } else {
        render(hwnd);
    }
}

fn sync_layout_menu(hwnd: HWND) {
    if let Some((prefs, writable)) = with_widget(|widget| (widget.prefs, widget.layout.is_some())) {
        native::sync_menu(hwnd, prefs, writable);
    }
}

fn window_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rect: RECT = unsafe { zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some((rect.left, rect.top))
}

fn save_window_origin(hwnd: HWND, origin: (i32, i32)) {
    let error = with_widget(|widget| {
        if !widget.position_writes_enabled {
            return None;
        }
        widget
            .position
            .as_mut()
            .and_then(|position| position.save(origin).err())
    })
    .flatten();
    if let Some(error) = error {
        with_widget(|widget| widget.notice = format!("窗口位置未保存：{error}"));
        render(hwnd);
    }
}

fn remember_programmatic_origin(hwnd: HWND, previous: Option<(i32, i32)>) {
    let current = window_origin(hwnd);
    with_widget(|widget| widget.last_origin = current);
    if let (Some(previous), Some(current)) = (previous, current) {
        if previous != current {
            save_window_origin(hwnd, current);
        }
    }
}

fn enter_move_loop(hwnd: HWND) {
    let current = window_origin(hwnd);
    with_widget(|widget| widget.last_origin = current);
}

fn exit_move_loop(hwnd: HWND) {
    let (previous, locked) =
        with_widget(|widget| (widget.last_origin, widget.prefs.locked)).unwrap_or((None, true));
    let current = window_origin(hwnd);
    with_widget(|widget| widget.last_origin = current);
    if !locked && previous.is_some() && current.is_some() && previous != current {
        save_window_origin(hwnd, current.unwrap());
    }
}

fn rescale_and_relayout(
    hwnd: HWND,
    prefs: Prefs,
    previous: Option<(i32, i32)>,
) -> Result<(), String> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let result = native::rescale(hwnd, BASE, prefs, None, dpi);
    apply_fonts(hwnd);
    layout_controls(hwnd);
    if result.is_ok() {
        remember_programmatic_origin(hwnd, previous);
    }
    result
}

fn locked_move_response(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if with_widget(|widget| widget.prefs.locked).unwrap_or(false) {
        unsafe { native::locked_move(hwnd, message, wparam, lparam) }
    } else {
        None
    }
}

fn choose_layout(hwnd: HWND, command_id: u32) -> bool {
    if harbor_widget_style::native::runtime::is_attached(hwnd) {
        let old = with_widget(|w| w.prefs).unwrap_or_default();
        if let Some(next) = native::choice(old, command_id) {
            if let Err(error) = harbor_widget_style::native::runtime::set_layout(hwnd, next) {
                with_widget(|w| w.notice = error);
            }
            return true;
        }
    }
    let Some((old, next)) = with_widget(|widget| {
        native::choice(widget.prefs, command_id).map(|next| (widget.prefs, next))
    })
    .flatten() else {
        return false;
    };
    if old == next {
        return true;
    }
    let saved = with_widget(|widget| {
        let Some(layout) = &mut widget.layout else {
            widget.notice = "组件缩放/锁定设置为只读。".into();
            return false;
        };
        match layout.save(next) {
            Ok(()) => {
                widget.prefs = next;
                true
            }
            Err(error) => {
                widget.notice = format!("组件布局未保存：{error}");
                false
            }
        }
    })
    .unwrap_or(false);
    if saved && old.scale != next.scale {
        let previous = window_origin(hwnd);
        if let Err(error) = rescale_and_relayout(hwnd, next, previous) {
            with_widget(|widget| widget.notice = format!("缩放已保存，窗口调整失败：{error}"));
        }
    }
    sync_layout_menu(hwnd);
    render(hwnd);
    true
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) =
        harbor_widget_style::native::runtime::dispatch(hwnd, message, wparam, lparam)
    {
        return result;
    }
    if let Some(result) = locked_move_response(hwnd, message, wparam, lparam) {
        return result;
    }
    match message {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = wparam as HDC;
            unsafe {
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                SetBkMode(dc, TRANSPARENT as i32);
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            }
        }
        WM_CREATE => {
            if let Err(error) = create_controls(hwnd) {
                with_widget(|widget| widget.notice = error);
                return -1;
            }
            layout_controls(hwnd);
            if unsafe { SetTimer(hwnd, TIMER_ID, REFRESH_MS, None) } == 0 {
                return -1;
            }
            0
        }
        WM_SIZE => {
            layout_controls(hwnd);
            0
        }
        WM_DPICHANGED => {
            let previous = window_origin(hwnd);
            if lparam != 0 {
                let suggested = unsafe { &*(lparam as *const RECT) };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        0,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            if let Err(error) = rescale_and_relayout(hwnd, prefs, previous) {
                with_widget(|widget| widget.notice = error);
            }
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE
            if message == WM_DISPLAYCHANGE || wparam == SPI_SETWORKAREA as usize =>
        {
            let prefs = with_widget(|widget| widget.prefs).unwrap_or_default();
            let previous = window_origin(hwnd);
            if let Err(error) = rescale_and_relayout(hwnd, prefs, previous) {
                with_widget(|widget| widget.notice = error);
            }
            0
        }
        WM_ENTERSIZEMOVE => {
            enter_move_loop(hwnd);
            0
        }
        WM_EXITSIZEMOVE => {
            exit_move_loop(hwnd);
            0
        }
        WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            unsafe {
                InvalidateRect(hwnd, null(), 1);
                for control_id in ids::ALL {
                    InvalidateRect(GetDlgItem(hwnd, id(control_id)), null(), 1);
                }
            }
            0
        }
        WM_INITMENUPOPUP => {
            sync_layout_menu(hwnd);
            0
        }
        WM_TIMER if wparam == TIMER_ID => {
            tick(hwnd);
            0
        }
        WM_POWERBROADCAST if matches!(wparam, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
            tick(hwnd);
            1
        }
        WM_COMMAND => {
            let command_id = (wparam as u32) & 0xffff;
            let notification = ((wparam >> 16) & 0xffff) as u32;
            if lparam == 0 && choose_layout(hwnd, command_id) {
                return 0;
            }
            if notification == EN_KILLFOCUS
                && matches!(
                    command_id,
                    ids::ID_FOCUS_MINUTES
                        | ids::ID_SHORT_BREAK_MINUTES
                        | ids::ID_LONG_BREAK_MINUTES
                        | ids::ID_ROUNDS
                        | ids::ID_AUTO_START
                )
            {
                update_settings(hwnd);
                return 0;
            }
            if notification == BN_CLICKED {
                match command_id {
                    ids::ID_AUTO_START => update_settings(hwnd),
                    ids::ID_START_PAUSE
                    | ids::ID_SKIP
                    | ids::ID_RESET_CURRENT
                    | ids::ID_RESET_ALL => command_action(hwnd, command_id),
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            tick(hwnd);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, TIMER_ID);
                if with_widget(|widget| widget.post_quit).unwrap_or(false) {
                    PostQuitMessage(0);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_class() -> Result<(), String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = wide(CLASS);
        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: LoadIconW(0, IDI_APPLICATION),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&window_class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "注册番茄钟窗口类失败：{}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

// Apply only the actual instance; common Store owns persistence for these fields.
fn apply_unified_layout(hwnd: HWND, next: Prefs) -> Result<(), String> {
    let old = with_widget(|w| {
        let old = w.prefs;
        w.prefs = next;
        old
    })
    .ok_or("统一样式组件状态已退出")?;
    if old.scale != next.scale {
        native::rescale(
            hwnd,
            BASE,
            next,
            None,
            unsafe { GetDpiForWindow(hwnd) }.max(96),
        )?;
    }
    apply_fonts(hwnd);
    layout_controls(hwnd);
    native::sync_menu(hwnd, next, true);
    Ok(())
}

fn create_window(widget: Widget, visible: bool) -> Result<HWND, String> {
    register_class()?;
    let prefs = widget.prefs;
    let saved_position = widget.position.as_ref().and_then(PositionStore::get);
    WIDGET.with(|slot| *slot.borrow_mut() = Some(widget));
    let menu = match native::menu() {
        Ok(menu) => menu,
        Err(error) => {
            drop_state();
            return Err(error);
        }
    };
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex_style = WS_EX_CONTROLPARENT;
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let area = match native::work_area(saved_position) {
        Ok(area) => area,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            drop_state();
            return Err(error);
        }
    };
    let rect = match native::placement(BASE, prefs, dpi, style, ex_style, area, saved_position, 20)
    {
        Ok(rect) => rect,
        Err(error) => {
            unsafe { DestroyMenu(menu) };
            drop_state();
            return Err(error);
        }
    };
    let class_name = wide(CLASS);
    let title = wide(TITLE);
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            menu,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd == 0 {
        unsafe { DestroyMenu(menu) };
        drop_state();
        return Err(format!(
            "创建番茄钟窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let initial_origin = window_origin(hwnd).unwrap_or((rect.left, rect.top));
    with_widget(|widget| widget.last_origin = Some(initial_origin));
    sync_layout_menu(hwnd);
    let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
    if actual_dpi != 0 && actual_dpi != dpi {
        if let Err(error) = native::rescale(hwnd, BASE, prefs, None, actual_dpi) {
            with_widget(|widget| widget.notice = format!("窗口缩放调整失败：{error}"));
        }
        apply_fonts(hwnd);
        layout_controls(hwnd);
        let current_origin = window_origin(hwnd);
        with_widget(|widget| widget.last_origin = current_origin);
    }
    if let Some(identity) = with_widget(|w| w.style_identity.clone()).flatten() {
        let seed = harbor_widget_style::runtime::Seed {
            layout: prefs,
            ..Default::default()
        };
        if let Err(error) = harbor_widget_style::native::runtime::attach(
            hwnd,
            identity,
            seed,
            harbor_widget_style::native::runtime::Consumer {
                layout: apply_unified_layout,
                paint: harbor_widget_style::native::runtime::PaintMode::Background,
            },
        ) {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err(error);
        }
    }
    if visible {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNORMAL);
            UpdateWindow(hwnd);
        }
        with_widget(|widget| widget.position_writes_enabled = true);
    }
    Ok(hwnd)
}

fn drop_state() {
    let old = WIDGET.with(|slot| slot.borrow_mut().take());
    // Called only after DestroyWindow returns so no live child references a
    // font released by ControlFonts::drop.
    drop(old);
}

fn message_loop(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "番茄钟消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// Launch the profile-local, single-instance native focus timer.
pub(super) fn run() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let data_dir = store::data_directory()?;
    let owner = match acquire(&data_dir, "pomodoro.instance.lock", CLASS)? {
        Instance::Owner(file) => file,
        Instance::Existing => return Ok(()),
    };
    let hwnd = create_window(Widget::open()?, true)?;
    let result = message_loop(hwnd);
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    drop_state();
    drop(owner);
    result
}

fn send_command(hwnd: HWND, control_id: u32) {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    unsafe {
        SendMessageW(
            hwnd,
            WM_COMMAND,
            (control_id as u16 as usize) | ((BN_CLICKED as usize) << 16),
            control as LPARAM,
        );
    }
}

fn measure_control_line(hwnd: HWND, control_id: u32) -> Result<i32, String> {
    let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
    if control == 0 {
        return Err(format!("番茄钟标题控件 {control_id} 不存在"));
    }
    let font = unsafe { SendMessageW(control, WM_GETFONT, 0, 0) as HFONT };
    if font == 0 {
        return Err(format!("番茄钟标题控件 {control_id} 缺少字体"));
    }
    let dc = unsafe { CreateCompatibleDC(0) };
    if dc == 0 {
        return Err("创建番茄钟标题行高测量 DC 失败".into());
    }
    let old_font = unsafe { SelectObject(dc, font) };
    if old_font == 0 || old_font as isize == -1 {
        unsafe { DeleteDC(dc) };
        return Err("选择番茄钟标题测量字体失败".into());
    }
    let sample = wide("国Ag");
    let mut extent: SIZE = unsafe { zeroed() };
    let measured = unsafe { GetTextExtentPoint32W(dc, sample.as_ptr(), 3, &mut extent) };
    unsafe {
        SelectObject(dc, old_font);
        DeleteDC(dc);
    }
    if measured == 0 {
        Err("测量番茄钟标题行高失败".into())
    } else {
        Ok(extent.cy)
    }
}

fn check_hidden_layout(hwnd: HWND) -> Result<(), String> {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as u32 };
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
    for percent in [75, 200] {
        let client_width = (BASE[0] as f32 * percent as f32 / 100.).round() as i32;
        let client_height = (BASE[1] as f32 * percent as f32 / 100.).round() as i32;
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: client_width,
            bottom: client_height,
        };
        if unsafe { AdjustWindowRectExForDpi(&mut outer, style, 1, ex_style, dpi) } == 0 {
            return Err("计算番茄钟自检窗口尺寸失败".into());
        }
        let width = outer.right - outer.left;
        let height = outer.bottom - outer.top;
        if unsafe { SetWindowPos(hwnd, 0, 0, 0, width, height, SWP_NOACTIVATE | SWP_NOZORDER) } == 0
        {
            return Err(format!("调整番茄钟 {percent}% 隐藏自检窗口失败"));
        }
        apply_fonts(hwnd);
        layout_controls(hwnd);

        let scale = native::client_scale(hwnd, BASE);
        if (scale - percent as f32 / 100.).abs() > 0.005 {
            return Err(format!(
                "番茄钟 {percent}% 自检窗口缩放不符：实际 {scale:.3}"
            ));
        }
        let mut client: RECT = unsafe { zeroed() };
        if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
            return Err("读取番茄钟自检客户区失败".into());
        }
        let client_width = client.right - client.left;
        let client_height = client.bottom - client.top;
        let mut boxes = Vec::with_capacity(ids::ALL.len());
        for control_id in ids::ALL {
            let control = unsafe { GetDlgItem(hwnd, id(control_id)) };
            if control == 0 {
                return Err(format!("番茄钟 {percent}% 自检缺少控件 {control_id}"));
            }
            let mut rect: RECT = unsafe { zeroed() };
            if unsafe { GetWindowRect(control, &mut rect) } == 0 {
                return Err(format!("读取番茄钟控件 {control_id} 的尺寸失败"));
            }
            let mut points = [
                POINT {
                    x: rect.left,
                    y: rect.top,
                },
                POINT {
                    x: rect.right,
                    y: rect.bottom,
                },
            ];
            unsafe { MapWindowPoints(0, hwnd, points.as_mut_ptr(), points.len() as u32) };
            rect = RECT {
                left: points[0].x,
                top: points[0].y,
                right: points[1].x,
                bottom: points[1].y,
            };
            if rect.left < 0
                || rect.top < 0
                || rect.right > client_width
                || rect.bottom > client_height
                || rect.right <= rect.left
                || rect.bottom <= rect.top
            {
                return Err(format!(
                    "番茄钟 {percent}% 控件 {control_id} 超出客户区：({}, {}, {}, {})，客户区 {client_width}x{client_height}",
                    rect.left, rect.top, rect.right, rect.bottom
                ));
            }
            boxes.push((control_id, rect));
        }
        for (index, (first_id, first)) in boxes.iter().enumerate() {
            for (second_id, second) in boxes.iter().skip(index + 1) {
                let overlap_width = first.right.min(second.right) - first.left.max(second.left);
                let overlap_height = first.bottom.min(second.bottom) - first.top.max(second.top);
                if overlap_width > 1 && overlap_height > 1 {
                    return Err(format!(
                        "番茄钟 {percent}% 控件 {first_id} 与 {second_id} 重叠 {overlap_width}x{overlap_height}"
                    ));
                }
            }
        }
        for control_id in [ids::ID_PHASE, ids::ID_REMAINING] {
            let rect = boxes
                .iter()
                .find(|(candidate, _)| *candidate == control_id)
                .map(|(_, rect)| rect)
                .ok_or_else(|| format!("番茄钟标题控件 {control_id} 不在自检布局中"))?;
            let line_height = measure_control_line(hwnd, control_id)?;
            if line_height > rect.bottom - rect.top + 1 {
                return Err(format!(
                    "番茄钟 {percent}% 标题 {control_id} 行高 {line_height}px 超出控件高度 {}px",
                    rect.bottom - rect.top
                ));
            }
        }
    }
    Ok(())
}

/// Verify actual hidden native controls without acquiring the real profile lock.
pub(super) fn self_check() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let sample = ClockSample {
        wall_ms: 1_800_000_000_000,
        monotonic_ms: 10_000,
    };
    TEST_CLOCK.with(|slot| slot.set(Some(sample)));
    let result = (|| {
        let hwnd = create_window(Widget::for_self_check(), false)?;
        let checks = (|| {
            for control_id in ids::ALL {
                if unsafe { GetDlgItem(hwnd, id(control_id)) } == 0 {
                    return Err(format!("番茄钟隐藏窗口缺少原生控件 {control_id}"));
                }
            }
            if text(unsafe { GetDlgItem(hwnd, id(ids::ID_PHASE)) }) != "专注" {
                return Err("番茄钟阶段文本控件未显示专注阶段".into());
            }
            if unsafe { GetDlgItem(hwnd, id(ids::ID_FOCUS_MINUTES)) } == 0 {
                return Err("番茄钟分钟输入框不可用".into());
            }
            if !with_widget(|widget| widget.position.is_none() && !widget.position_writes_enabled)
                .unwrap_or(false)
            {
                return Err("番茄钟隐藏自检触碰了 profile 窗口位置存储".into());
            }
            with_widget(|widget| widget.prefs.locked = false);
            if locked_move_response(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0).is_some() {
                return Err("未锁定的番茄钟拦截了原生 SC_MOVE".into());
            }
            with_widget(|widget| widget.prefs.locked = true);
            if locked_move_response(hwnd, WM_SYSCOMMAND, SC_MOVE as usize, 0) != Some(0)
                || locked_move_response(hwnd, WM_CREATE, 0, 0).is_some()
            {
                return Err("番茄钟锁定移动处理或 WM_CREATE 重入自检失败".into());
            }
            with_widget(|widget| widget.prefs.locked = false);
            if phase_label(Phase::Focus) != "专注"
                || phase_label(Phase::ShortBreak) != "短休"
                || phase_label(Phase::LongBreak) != "长休"
            {
                return Err("番茄钟阶段跳过提示没有显示中文阶段名".into());
            }
            send_command(hwnd, ids::ID_START_PAUSE);
            TEST_CLOCK.with(|slot| {
                slot.set(Some(ClockSample {
                    wall_ms: sample.wall_ms + 10_000,
                    monotonic_ms: sample.monotonic_ms + 10_000,
                }))
            });
            send_command(hwnd, ids::ID_START_PAUSE);
            let paused =
                with_widget(|widget| widget.timer.status()).ok_or("番茄钟隐藏窗口没有状态")?;
            if paused != Status::Paused {
                return Err("原生开始/暂停按钮未暂停计时".into());
            }
            send_command(hwnd, ids::ID_START_PAUSE);
            TEST_CLOCK.with(|slot| {
                slot.set(Some(ClockSample {
                    wall_ms: sample.wall_ms + 20_000,
                    monotonic_ms: sample.monotonic_ms + 20_000,
                }))
            });
            tick(hwnd);
            let expected_focus_end = sample.monotonic_ms + 60_000;
            TEST_CLOCK.with(|slot| {
                slot.set(Some(ClockSample {
                    wall_ms: sample.wall_ms + 60_000,
                    monotonic_ms: expected_focus_end,
                }))
            });
            tick(hwnd);
            let (phase, completed) =
                with_widget(|widget| (widget.timer.phase(), widget.timer.completed_focus()))
                    .ok_or("番茄钟隐藏窗口没有阶段状态")?;
            if phase != Phase::ShortBreak || completed != 1 {
                return Err(format!(
                    "番茄钟计时结束/自动短休自检失败：phase={phase:?}, completed={completed}"
                ));
            }
            send_command(hwnd, ids::ID_SKIP);
            let (phase, round, completed) = with_widget(|widget| {
                (
                    widget.timer.phase(),
                    widget.timer.round(),
                    widget.timer.completed_focus(),
                )
            })
            .ok_or("番茄钟隐藏窗口没有跳过状态")?;
            if (phase, round, completed) != (Phase::Focus, 2, 1) {
                return Err("跳过短休未进入下一轮专注或更改完成计数".into());
            }
            if !with_widget(|widget| widget.notice.as_str() == "已跳过短休。").unwrap_or(false)
            {
                return Err("跳过短休提示未显示中文阶段名".into());
            }
            send_command(hwnd, ids::ID_SKIP);
            if with_widget(|widget| widget.timer.completed_focus()) != Some(1) {
                return Err("跳过专注被错误计入完成次数".into());
            }
            if !with_widget(|widget| widget.notice.as_str() == "已跳过专注。").unwrap_or(false)
            {
                return Err("跳过专注提示未显示中文阶段名".into());
            }
            send_command(hwnd, ids::ID_RESET_CURRENT);
            send_command(hwnd, ids::ID_RESET_ALL);
            let final_state = with_widget(|widget| {
                (
                    widget.timer.phase(),
                    widget.timer.round(),
                    widget.timer.completed_focus(),
                    widget.timer.status(),
                )
            })
            .ok_or("番茄钟隐藏窗口没有重置状态")?;
            if final_state != (Phase::Focus, 1, 0, Status::Idle) {
                return Err("番茄钟当前/全部重置控件自检失败".into());
            }
            check_hidden_layout(hwnd)
        })();
        unsafe { DestroyWindow(hwnd) };
        drop_state();
        checks
    })();
    TEST_CLOCK.with(|slot| slot.set(None));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(status: Status) -> RenderState {
        RenderState {
            phase: Phase::Focus,
            round: 1,
            completed: 0,
            settings: Settings::default(),
            remaining_seconds: 1_500,
            status,
            notice: String::new(),
            writable: true,
        }
    }

    #[test]
    fn unchanged_idle_and_paused_ticks_do_not_schedule_any_control_updates() {
        for status in [Status::Idle, Status::Paused] {
            let current = state(status);
            assert_eq!(
                render_plan(Some(&current), &current),
                None,
                "unchanged {status:?} timer tick"
            );
        }
    }

    #[test]
    fn running_tick_updates_only_when_the_displayed_second_changes() {
        let current = state(Status::Running);
        assert_eq!(render_plan(Some(&current), &current), None);
        let mut next = current.clone();
        next.remaining_seconds -= 1;
        assert_eq!(
            render_plan(Some(&current), &next),
            Some(RenderPlan {
                full: false,
                remaining: true,
            })
        );
    }

    #[test]
    fn phase_state_settings_notice_and_writability_changes_refresh_the_full_view() {
        let current = state(Status::Running);
        let mut changed = current.clone();
        changed.phase = Phase::ShortBreak;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.round += 1;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.completed += 1;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.settings.focus_minutes += 1;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.status = Status::Paused;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.notice.push('已');
        assert!(render_plan(Some(&current), &changed).unwrap().full);
        changed = current.clone();
        changed.writable = false;
        assert!(render_plan(Some(&current), &changed).unwrap().full);
    }

    #[test]
    fn skipped_phase_labels_are_chinese_without_changing_json_phase_names() {
        assert_eq!(phase_label(Phase::Focus), "专注");
        assert_eq!(phase_label(Phase::ShortBreak), "短休");
        assert_eq!(phase_label(Phase::LongBreak), "长休");
        assert_eq!(serde_json::to_string(&Phase::Focus).unwrap(), "\"focus\"");
        assert_eq!(
            serde_json::to_string(&Phase::ShortBreak).unwrap(),
            "\"short_break\""
        );
        assert_eq!(
            serde_json::to_string(&Phase::LongBreak).unwrap(),
            "\"long_break\""
        );
    }
}

#[cfg(test)]
#[test]
fn d08_production_constructor_consumes_common_style_identity() {
    let dir = std::env::temp_dir().join(format!(
        "d08-Pomodoro-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let identity = harbor_widget_style::runtime::Identity::new(
        &dir,
        harbor_widget_style::Kind::Pomodoro,
        "primary",
    )
    .unwrap();
    let mut widget = Widget::for_self_check();
    widget.style_identity = Some(identity.clone());
    let hwnd = create_window(widget, false).unwrap();
    let result = harbor_widget_style::native::runtime::verify_consumer(hwnd);
    unsafe {
        DestroyWindow(hwnd);
    }
    drop_state();
    result.unwrap();
    assert!(harbor_widget_style::native::runtime::monitor(hwnd).is_err());
    let mut widget = Widget::for_self_check();
    widget.style_identity = Some(identity.clone());
    let second = create_window(widget, false).unwrap();
    let restored = harbor_widget_style::native::runtime::monitor(second).unwrap();
    assert_eq!((restored.applied.theme, restored.applied.locked), (2, true));
    unsafe {
        SendMessageW(second, WM_CLOSE, 0, 0);
    }
    drop_state();
    assert!(!harbor_widget_style::runtime::should_restore(&identity).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
