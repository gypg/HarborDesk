use crate::{
    controls::*, wasapi::Wasapi, CaptureFactory, Controller, Snapshot, Status, StopReason,
    WINDOW_CLASS,
};
use harbor_app_preferences::{
    runtime::{current_runtime_policy, preferences_changed_message, ThemeSurface},
    ui_kit::{self, PixelBuffer, SkinOptions},
    scale_dip, tr, Language, RuntimePolicy,
};
use harbor_audio_spectrum_core::{visual_bins, VISUAL_BINS};
use std::{
    cell::UnsafeCell,
    mem::{size_of, zeroed},
    ptr::null,
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::SS_LEFT,
        Threading::{GetStartupInfoW, STARTUPINFOW},
    },
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{
            EnableWindow, GetFocus, IsWindowEnabled, SetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE,
        },
        WindowsAndMessaging::*,
    },
};

mod graph;
pub(crate) mod verification;
const TIMER: usize = 1;
const POLL_MS: u32 = 16;
const GRAPH_CLASS: &str = "HarborDesk.AudioSpectrumGraph.v1";
const HELP_TEXT: &str = "24 频带 · 32 列 · 1/2/3 样式 · G 音乐门控 · S 开始 · P 暂停 · Esc 停止";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}
fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}
fn px_scaled(dip: i32, dpi: u32, scale: u16) -> i32 {
    scale_dip(dip, dpi, scale)
}
fn ui_scale(hwnd: HWND) -> u16 {
    unsafe { state(hwnd) }
        .map(|s| s.theme.interface_scale())
        .unwrap_or(100)
}
fn ui_language(hwnd: HWND) -> Language {
    unsafe { state(hwnd) }
        .map(|s| s.theme.language())
        .unwrap_or(Language::SimplifiedChinese)
}
fn effective_poll_ms(policy: &RuntimePolicy) -> u32 {
    if policy.game_mode || policy.pause_background_effects {
        120
    } else if policy.balanced {
        33
    } else {
        POLL_MS
    }
}
fn window_title(lang: Language) -> &'static str {
    tr(
        lang,
        "HarborDesk · 音频频谱",
        "HarborDesk · 音訊頻譜",
        "HarborDesk · Audio Spectrum",
    )
}
fn help_text(lang: Language, policy: &RuntimePolicy) -> &'static str {
    if policy.game_mode {
        tr(
            lang,
            "游戏模式已启用 · 频谱已降频 · 1/2/3 样式 · G 音乐门控 · S 开始 · P 暂停 · Esc 停止",
            "遊戲模式已啟用 · 頻譜已降頻 · 1/2/3 樣式 · G 音樂門控 · S 開始 · P 暫停 · Esc 停止",
            "Game Mode active · Throttled · 1/2/3 style · G music gate · S start · P pause · Esc stop",
        )
    } else {
        tr(
            lang,
            HELP_TEXT,
            "24 頻帶 · 32 列 · 1/2/3 樣式 · G 音樂門控 · S 開始 · P 暫停 · Esc 停止",
            "24 bands · 32 cols · 1/2/3 style · G music gate · S start · P pause · Esc stop",
        )
    }
}

struct NativeState {
    controller: Controller,
    timer: bool,
    font: HFONT,
    theme: ThemeSurface,
    policy: RuntimePolicy,
    poll_ms: u32,
    policy_ticks: u32,
    owns_loop: bool,
    quit_posted: bool,
    closing: bool,
    probe: bool,
    error: Option<String>,
    last_text: String,
    last_info: String,
    style: graph::Style,
    bins: [f32; VISUAL_BINS],
    paused: bool,
    last_gate: Option<bool>,
}
struct NativeWindow {
    hwnd: HWND,
    state: Box<UnsafeCell<NativeState>>,
}
impl NativeWindow {
    fn alive(&self) -> bool {
        unsafe { GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self.state.get() as isize }
    }
    fn state(&self) -> &NativeState {
        unsafe { &*self.state.get() }
    }
}
impl Drop for NativeWindow {
    fn drop(&mut self) {
        if self.alive() {
            unsafe { DestroyWindow(self.hwnd) };
        }
        if self.state.get_mut().font != 0 {
            unsafe { DeleteObject(self.state.get_mut().font) };
        }
    }
}
unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut NativeState> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut NativeState).as_mut()
}

fn child(hwnd: HWND, class: &str, text: &str, id: i32, style: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}
fn rebuild_font(hwnd: HWND) {
    let mut metrics: NONCLIENTMETRICSW = unsafe { zeroed() };
    metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    let mut font: LOGFONTW = unsafe { zeroed() };
    if unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
            0,
        )
    } != 0
    {
        font = metrics.lfMessageFont;
    }
    font.lfHeight = -px_scaled(15, dpi(hwnd), ui_scale(hwnd)).max(10);
    let replacement = unsafe { CreateFontIndirectW(&font) };
    let replacement = if replacement == 0 {
        return;
    } else {
        replacement
    };
    let old =
        unsafe { state(hwnd).map(|s| std::mem::replace(&mut s.font, replacement)) }.unwrap_or(0);
    for id in [START, PAUSE, STOP, STATUS, INFO, GATE, HELP, PULSE, BLOCKS, WAVES] {
        unsafe { SendMessageW(GetDlgItem(hwnd, id), WM_SETFONT, replacement as usize, 1) };
    }
    if old != 0 {
        unsafe { DeleteObject(old) };
    }
}
fn gate_button_caption(lang: Language, enabled: bool) -> &'static str {
    if enabled {
        tr(lang, "音乐门控：开", "音樂門控：開", "Gate: On")
    } else {
        tr(lang, "音乐门控：关", "音樂門控：關", "Gate: Off")
    }
}

fn apply_localized_captions(hwnd: HWND) {
    let (lang, paused, gate, policy) = unsafe { state(hwnd) }
        .map(|s| {
            (
                s.theme.language(),
                s.paused,
                s.controller.music_gate_enabled(),
                s.policy.clone(),
            )
        })
        .unwrap_or_else(|| {
            (
                Language::SimplifiedChinese,
                false,
                true,
                harbor_app_preferences::Preferences::default().runtime_policy(&[]),
            )
        });
    unsafe {
        SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr());
        SetWindowTextW(GetDlgItem(hwnd, START), wide(tr(lang, "开始", "開始", "Start")).as_ptr());
        SetWindowTextW(
            GetDlgItem(hwnd, PAUSE),
            wide(if paused {
                tr(lang, "继续", "繼續", "Resume")
            } else {
                tr(lang, "暂停", "暫停", "Pause")
            })
            .as_ptr(),
        );
        SetWindowTextW(GetDlgItem(hwnd, STOP), wide(tr(lang, "停止", "停止", "Stop")).as_ptr());
        SetWindowTextW(
            GetDlgItem(hwnd, GATE),
            wide(gate_button_caption(lang, gate)).as_ptr(),
        );
        SetWindowTextW(GetDlgItem(hwnd, HELP), wide(help_text(lang, &policy)).as_ptr());
    }
}

fn reload_preferences(hwnd: HWND) {
    let rearm = unsafe {
        state(hwnd).map(|s| {
            let _ = s.theme.reload_from_env();
            let next_policy = current_runtime_policy(s.theme.preferences());
            let next_poll = effective_poll_ms(&next_policy);
            s.policy = next_policy;
            let changed = next_poll != s.poll_ms;
            s.poll_ms = next_poll;
            (s.timer && changed, next_poll)
        })
    };
    if let Some((true, poll_ms)) = rearm {
        unsafe { SetTimer(hwnd, TIMER, poll_ms, None) };
    }
    apply_localized_captions(hwnd);
    apply_skin(hwnd);
    rebuild_font(hwnd);
    layout(hwnd);
    render(hwnd);
    unsafe {
        InvalidateRect(hwnd, null(), 1);
        InvalidateRect(GetDlgItem(hwnd, GRAPH), null(), 1);
    }
}

fn apply_skin(hwnd: HWND) {
    let Some(palette) = (unsafe { state(hwnd).map(|s| s.theme.palette()) }) else {
        return;
    };
    let opts = SkinOptions {
        primary_ids: &[START],
        tonal_ids: &[GATE],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[],
    };
    ui_kit::skin_window(hwnd, palette, &opts);
}

fn layout(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let d = dpi(hwnd);
    let s = ui_scale(hwnd);
    let (width, height) = (rect.right.max(1), rect.bottom.max(1));
    let gap = px_scaled(14, d, s);
    let btn_gap = px_scaled(6, d, s);
    let group_gap = px_scaled(14, d, s);
    let inner_w = (width - gap * 2).max(6);
    let max_btn_w = ((inner_w - btn_gap * 4 - group_gap) / 6).max(1);
    let btn_w = px_scaled(82, d, s).min(max_btn_w);
    let btn_h = px_scaled(32, d, s);
    let status_y = gap + btn_h + px_scaled(8, d, s);
    let status_h = px_scaled(38, d, s);
    let graph_top = status_y + status_h + px_scaled(6, d, s);
    let help_h = px_scaled(24, d, s);
    let info_h = px_scaled(26, d, s);
    let help_y = (height - gap - help_h).max(graph_top + 1);
    let info_y = (help_y - px_scaled(4, d, s) - info_h).max(graph_top + 1);
    let graph_h = (info_y - px_scaled(8, d, s) - graph_top).max(1);
    let gate_w = px_scaled(142, d, s).min((inner_w / 2).max(60));
    let info_w = (inner_w - gate_w - btn_gap).max(1);
    let gate_x = gap + info_w + btn_gap;
    let mode_group_w = btn_w * 3 + btn_gap * 2;
    let modes_x = (width - gap - mode_group_w).max(gap + btn_w * 3 + btn_gap * 2 + 2);

    for (id, x, y, w, h) in [
        (START, gap, gap, btn_w, btn_h),
        (PAUSE, gap + btn_w + btn_gap, gap, btn_w, btn_h),
        (STOP, gap + (btn_w + btn_gap) * 2, gap, btn_w, btn_h),
        (PULSE, modes_x, gap, btn_w, btn_h),
        (BLOCKS, modes_x + btn_w + btn_gap, gap, btn_w, btn_h),
        (WAVES, modes_x + (btn_w + btn_gap) * 2, gap, btn_w, btn_h),
        (STATUS, gap, status_y, inner_w, status_h),
        (GRAPH, gap, graph_top, inner_w, graph_h),
        (INFO, gap, info_y, info_w, info_h),
        (GATE, gate_x, info_y, gate_w, info_h),
        (HELP, gap, help_y, inner_w, help_h),
    ] {
        unsafe {
            SetWindowPos(
                GetDlgItem(hwnd, id),
                0,
                x,
                y,
                w.max(1),
                h.max(1),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}
fn status_text(snapshot: &Snapshot) -> String {
    match snapshot.status {
        Status::Idle => "尚未启动 · 默认播放设备".into(),
        Status::Starting => "正在打开默认播放设备 · 可随时停止".into(),
        Status::Listening => "运行中 · 默认播放设备环回".into(),
        Status::Gated => "运行中 · 音乐门控已过滤非音乐音源（按 G 可切换）".into(),
        Status::Silent => "运行中 · 暂无音频包或设备静音，频带已清零".into(),
        Status::Stopped(StopReason::User) => "已停止".into(),
        Status::Stopped(StopReason::Paused) => "已暂停 · 播放设备已释放".into(),
        Status::Stopped(StopReason::Hidden) => "窗口隐藏后已停止".into(),
        Status::Stopped(StopReason::Minimized) => "窗口最小化后已停止".into(),
        Status::Stopped(StopReason::Closing) => "已停止并关闭".into(),
        Status::Failed(error) => format!("{error} · 已停止"),
        Status::Releasing => "正在释放音频资源 · 保持停止，等待线程退出".into(),
    }
}
fn sync_radio_tabstop(hwnd: HWND, selected: graph::Style) {
    let active_id = selected.button();
    for id in [PULSE, BLOCKS, WAVES] {
        let control = unsafe { GetDlgItem(hwnd, id) };
        if control == 0 {
            continue;
        }
        let style = unsafe { GetWindowLongPtrW(control, GWL_STYLE) } as u32;
        let next = if id == active_id {
            style | WS_TABSTOP
        } else {
            style & !WS_TABSTOP
        };
        if next != style {
            unsafe { SetWindowLongPtrW(control, GWL_STYLE, next as isize) };
        }
    }
}
fn set_button_enabled(hwnd: HWND, id: i32, enable: bool, fallback_ids: &[i32]) {
    let control = unsafe { GetDlgItem(hwnd, id) };
    if control == 0 {
        return;
    }
    let currently_enabled = unsafe { IsWindowEnabled(control) != 0 };
    if currently_enabled == enable {
        return;
    }
    if !enable && unsafe { GetFocus() } == control {
        for &candidate in fallback_ids {
            let target = unsafe { GetDlgItem(hwnd, candidate) };
            if target != 0 && target != control && unsafe { IsWindowEnabled(target) != 0 } {
                unsafe { SetFocus(target) };
                break;
            }
        }
    }
    unsafe { EnableWindow(control, enable as i32) };
}
fn render(hwnd: HWND) {
    let Some((snapshot, worker, closing, error, selected_style, music_gate)) = (unsafe {
        state(hwnd).map(|s| {
            (
                s.controller.snapshot().clone(),
                s.controller.has_worker(),
                s.closing,
                s.error.clone(),
                s.style,
                s.controller.music_gate_enabled(),
            )
        })
    }) else {
        return;
    };
    let bins = visual_bins(&snapshot.levels);
    let paused = snapshot.status == Status::Stopped(StopReason::Paused);
    let text = error.unwrap_or_else(|| status_text(&snapshot));
    let gate_label = if music_gate { "开" } else { "关" };
    let info = snapshot
        .format
        .map_or_else(|| format!("默认播放设备   ·   音乐门控：{gate_label}"), |format| {
            format!(
                "{} Hz   ·   {} 声道   ·   {:.0}–{:.0} Hz   ·   音乐门控：{gate_label}",
                format.sample_rate, format.channels, snapshot.low_hz, snapshot.high_hz
            )
        });
    let (redraw, status_changed, info_changed, pause_changed, gate_changed) = unsafe {
        let Some(panel) = state(hwnd) else { return };
        let result = (
            panel.bins != bins,
            panel.last_text != text,
            panel.last_info != info,
            panel.paused != paused,
            panel.last_gate != Some(music_gate),
        );
        panel.bins = bins;
        panel.paused = paused;
        panel.last_gate = Some(music_gate);
        if result.1 {
            panel.last_text.clone_from(&text);
        }
        if result.2 {
            panel.last_info.clone_from(&info);
        }
        result
    };
    unsafe {
        if status_changed {
            SetWindowTextW(GetDlgItem(hwnd, STATUS), wide(&text).as_ptr());
        }
        if info_changed {
            SetWindowTextW(GetDlgItem(hwnd, INFO), wide(&info).as_ptr());
        }
        if gate_changed {
            let lang = ui_language(hwnd);
            SetWindowTextW(
                GetDlgItem(hwnd, GATE),
                wide(gate_button_caption(lang, music_gate)).as_ptr(),
            );
        }
        if pause_changed {
            let lang = ui_language(hwnd);
            let caption = if paused {
                tr(lang, "继续", "繼續", "Resume")
            } else {
                tr(lang, "暂停", "暫停", "Pause")
            };
            SetWindowTextW(GetDlgItem(hwnd, PAUSE), wide(caption).as_ptr());
        }
        let can_start = !worker && !closing && !paused;
        let can_stop = (worker || paused) && !closing && snapshot.status != Status::Releasing;
        let style_id = selected_style.button();
        // Enable newly available buttons before disabling the currently focused one so focus migrates cleanly.
        if can_start {
            set_button_enabled(hwnd, START, true, &[style_id]);
        }
        if can_stop {
            set_button_enabled(hwnd, PAUSE, true, &[style_id]);
            set_button_enabled(hwnd, STOP, true, &[style_id]);
        }
        if !can_start {
            set_button_enabled(hwnd, START, false, &[PAUSE, STOP, style_id]);
        }
        if !can_stop {
            set_button_enabled(hwnd, PAUSE, false, &[START, style_id]);
            set_button_enabled(hwnd, STOP, false, &[START, style_id]);
        }
        if redraw {
            InvalidateRect(GetDlgItem(hwnd, GRAPH), null(), 0);
        }
    }
}
fn timer_off(hwnd: HWND) {
    unsafe {
        KillTimer(hwnd, TIMER);
        if let Some(s) = state(hwnd) {
            s.timer = false;
        }
    }
}
fn timer_on(hwnd: HWND) -> bool {
    let poll_ms = unsafe {
        state(hwnd).map(|s| {
            let next_policy = current_runtime_policy(s.theme.preferences());
            s.poll_ms = effective_poll_ms(&next_policy);
            s.policy = next_policy;
            s.poll_ms
        })
    }
    .unwrap_or(POLL_MS);
    let created = unsafe { SetTimer(hwnd, TIMER, poll_ms, None) } != 0;
    unsafe {
        if let Some(s) = state(hwnd) {
            s.timer = created;
        }
    }
    created
}
fn is_active_or_paused(hwnd: HWND) -> bool {
    unsafe { state(hwnd).is_some_and(|s| s.controller.has_worker() || s.paused) }
}
fn stop(hwnd: HWND, reason: StopReason) -> bool {
    timer_off(hwnd);
    let result = unsafe {
        state(hwnd).map(|s| {
            s.error = None;
            if reason == StopReason::Closing {
                s.controller.close()
            } else {
                s.controller.stop(reason)
            }
        })
    };
    let done = matches!(result, Some(Ok(())));
    if !done {
        // Only teardown is polled after cancellation; no new packets are
        // consumed or published. Keep ownership until we can join the worker.
        timer_on(hwnd);
    }
    render(hwnd);
    done
}
fn start(hwnd: HWND) {
    let permitted = unsafe {
        IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 || state(hwnd).is_some_and(|s| s.probe)
    };
    if !permitted {
        return;
    }
    unsafe {
        if let Some(s) = state(hwnd) {
            if s.closing || s.controller.has_worker() {
                return;
            }
            s.error = s.controller.start().err();
        }
    }
    let worker = unsafe { state(hwnd).is_some_and(|s| s.controller.has_worker()) };
    if worker && !timer_on(hwnd) {
        stop(hwnd, StopReason::User);
        unsafe {
            if let Some(s) = state(hwnd) {
                s.error = Some("无法启动频谱界面定时器，采样已停止".into());
            }
        }
    }
    render(hwnd);
}
fn click_if_enabled(hwnd: HWND, id: i32) -> bool {
    let button = unsafe { GetDlgItem(hwnd, id) };
    if button != 0 && unsafe { IsWindowEnabled(button) != 0 } {
        unsafe { SendMessageW(button, BM_CLICK, 0, 0) };
        true
    } else {
        false
    }
}

unsafe extern "system" fn graph_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if msg != WM_PAINT && msg != WM_PRINTCLIENT {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let mut paint: PAINTSTRUCT = zeroed();
    let dc = if msg == WM_PAINT {
        BeginPaint(hwnd, &mut paint)
    } else {
        wp as HDC
    };
    let mut rect: RECT = zeroed();
    GetClientRect(hwnd, &mut rect);
    let parent = GetParent(hwnd);
    let (style, levels) = state(parent)
        .map(|panel| (panel.style, panel.bins))
        .unwrap_or_default();
    graph::draw(dc, rect, dpi(parent), style, &levels);
    if msg == WM_PAINT {
        EndPaint(hwnd, &paint);
    }
    0
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_CREATE => {
            let mode = (BS_PUSHLIKE | BS_AUTORADIOBUTTON) as u32;
            let controls = [
                child(
                    hwnd,
                    "BUTTON",
                    "开始",
                    START,
                    WS_GROUP | WS_TABSTOP | BS_PUSHBUTTON as u32,
                ),
                child(hwnd, "BUTTON", "暂停", PAUSE, WS_TABSTOP | BS_PUSHBUTTON as u32),
                child(hwnd, "BUTTON", "停止", STOP, WS_TABSTOP | BS_PUSHBUTTON as u32),
                child(hwnd, "BUTTON", "Pulse", PULSE, WS_GROUP | WS_TABSTOP | mode),
                child(hwnd, "BUTTON", "Blocks", BLOCKS, mode),
                child(hwnd, "BUTTON", "Waves", WAVES, mode),
                child(hwnd, "STATIC", "", STATUS, SS_LEFT),
                child(hwnd, "STATIC", "", INFO, SS_LEFT),
                child(
                    hwnd,
                    "BUTTON",
                    "音乐门控：开",
                    GATE,
                    WS_TABSTOP | BS_PUSHBUTTON as u32,
                ),
                child(hwnd, GRAPH_CLASS, "音频频带", GRAPH, 0),
                child(hwnd, "STATIC", HELP_TEXT, HELP, SS_LEFT),
            ];
            if controls.contains(&0) {
                return -1;
            }
            SendMessageW(GetDlgItem(hwnd, PULSE), BM_SETCHECK, 1, 0);
            sync_radio_tabstop(hwnd, graph::Style::Pulse);
            apply_localized_captions(hwnd);
            rebuild_font(hwnd);
            layout(hwnd);
            render(hwnd);
            apply_skin(hwnd);
            0
        }
        WM_COMMAND => {
            if wp >> 16 == BN_CLICKED as usize {
                let command = wp as i32 & 0xffff;
                match command {
                    START => start(hwnd),
                    PAUSE if state(hwnd).is_some_and(|panel| panel.paused) => start(hwnd),
                    PAUSE => {
                        if state(hwnd).is_some_and(|panel| panel.controller.has_worker()) {
                            stop(hwnd, StopReason::Paused);
                        }
                    }
                    STOP => {
                        if is_active_or_paused(hwnd) {
                            stop(hwnd, StopReason::User);
                        }
                    }
                    GATE => {
                        if let Some(panel) = state(hwnd) {
                            let next = !panel.controller.music_gate_enabled();
                            panel.controller.set_music_gate_enabled(next);
                        }
                        render(hwnd);
                    }
                    PULSE..=WAVES => {
                        if let (Some(panel), Some(style)) =
                            (state(hwnd), graph::Style::from_button(command))
                        {
                            panel.style = style;
                            sync_radio_tabstop(hwnd, style);
                        }
                        for id in [PULSE, BLOCKS, WAVES] {
                            InvalidateRect(GetDlgItem(hwnd, id), null(), 0);
                        }
                        InvalidateRect(GetDlgItem(hwnd, GRAPH), null(), 0);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_TIMER if wp == TIMER => {
            let (worker, closing, rearm) = state(hwnd)
                .map(|s| {
                    s.controller.poll();
                    s.policy_ticks = s.policy_ticks.wrapping_add(1);
                    let mut rearm = None;
                    if s.policy_ticks % 30 == 0 {
                        let next_policy = current_runtime_policy(s.theme.preferences());
                        let next_poll = effective_poll_ms(&next_policy);
                        if next_policy != s.policy || next_poll != s.poll_ms {
                            s.poll_ms = next_poll;
                            let lang = s.theme.language();
                            rearm = Some((next_poll, lang, next_policy.clone()));
                            s.policy = next_policy;
                        }
                    }
                    (s.controller.has_worker(), s.closing, rearm)
                })
                .unwrap_or((false, false, None));
            if let Some((next_poll, lang, policy)) = rearm {
                if worker {
                    SetTimer(hwnd, TIMER, next_poll, None);
                }
                SetWindowTextW(GetDlgItem(hwnd, HELP), wide(help_text(lang, &policy)).as_ptr());
            }
            if !worker {
                timer_off(hwnd);
            }
            render(hwnd);
            if !worker && closing {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_SHOWWINDOW => {
            if wp == 0 {
                if is_active_or_paused(hwnd) {
                    stop(hwnd, StopReason::Hidden);
                } else {
                    timer_off(hwnd);
                }
            }
            // Show/restore deliberately never starts capture.
            0
        }
        WM_SIZE => {
            if wp == SIZE_MINIMIZED as usize {
                if is_active_or_paused(hwnd) {
                    stop(hwnd, StopReason::Minimized);
                } else {
                    timer_off(hwnd);
                }
            }
            layout(hwnd);
            0
        }
        WM_POWERBROADCAST if wp == 4 => {
            if is_active_or_paused(hwnd) {
                stop(hwnd, StopReason::Hidden);
            } else {
                timer_off(hwnd);
            }
            1
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            info.ptMinTrackSize.x = px_scaled(420, dpi(hwnd), ui_scale(hwnd));
            info.ptMinTrackSize.y = px_scaled(340, dpi(hwnd), ui_scale(hwnd));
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
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            rebuild_font(hwnd);
            layout(hwnd);
            InvalidateRect(GetDlgItem(hwnd, GRAPH), null(), 0);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        m if m != 0 && m == preferences_changed_message() => {
            reload_preferences(hwnd);
            0
        }
        WM_ERASEBKGND => {
            if let Some(s) = state(hwnd) {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                let w = (r.right - r.left).max(1);
                let h = (r.bottom - r.top).max(1);
                let tokens = s.theme.tokens();
                let mut buf = PixelBuffer::new(w, h, tokens.canvas);
                let mut gr: RECT = zeroed();
                let graph = GetDlgItem(hwnd, GRAPH);
                if graph != 0 && GetWindowRect(graph, &mut gr) != 0 {
                    MapWindowPoints(0, hwnd, &mut gr as *mut RECT as *mut POINT, 2);
                    let pad = px_scaled(3, dpi(hwnd), ui_scale(hwnd)) as f32;
                    buf.draw_card(
                        gr.left as f32 - pad,
                        gr.top as f32 - pad,
                        (gr.right - gr.left) as f32 + pad * 2.0,
                        (gr.bottom - gr.top) as f32 + pad * 2.0,
                        px_scaled(10, dpi(hwnd), ui_scale(hwnd)) as f32,
                        &tokens,
                    );
                }
                ui_kit::present_buffer(wp as HDC, 0, 0, &buf, |_| {});
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            if let Some(s) = state(hwnd) {
                let id = GetDlgCtrlID(lp);
                let muted = id == INFO || id == HELP || IsWindowEnabled(lp) == 0;
                let brush = if muted {
                    s.theme.ctl_color_muted(wp as isize)
                } else {
                    s.theme.ctl_color(wp as isize, false)
                };
                if brush != 0 {
                    return brush;
                }
            }
            SetBkColor(wp as HDC, GetSysColor(COLOR_WINDOW));
            SetTextColor(
                wp as HDC,
                GetSysColor(if IsWindowEnabled(lp) != 0 {
                    COLOR_WINDOWTEXT
                } else {
                    COLOR_GRAYTEXT
                }),
            );
            GetSysColorBrush(COLOR_WINDOW)
        }
        WM_CLOSE => {
            if let Some(s) = state(hwnd) {
                s.closing = true;
            }
            if stop(hwnd, StopReason::Closing) {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            timer_off(hwnd);
            let quit = state(hwnd).is_some_and(|s| {
                let _ = s.controller.close();
                let owns = std::mem::replace(&mut s.owns_loop, false);
                s.quit_posted = owns;
                owns
            });
            if quit {
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_window(factory: Arc<dyn CaptureFactory>, probe: bool) -> Result<NativeWindow, String> {
    let theme = ThemeSurface::from_env();
    let policy = current_runtime_policy(theme.preferences());
    let poll_ms = effective_poll_ms(&policy);
    let initial_lang = theme.language();
    let initial_scale = theme.interface_scale();
    let state = Box::new(UnsafeCell::new(NativeState {
        controller: Controller::new(factory),
        timer: false,
        font: 0,
        theme,
        policy,
        poll_ms,
        policy_ticks: 0,
        owns_loop: false,
        quit_posted: false,
        closing: false,
        probe,
        error: None,
        last_text: String::new(),
        last_info: String::new(),
        bins: [0.; VISUAL_BINS],
        style: graph::Style::default(),
        paused: false,
        last_gate: None,
    }));
    let module = unsafe { GetModuleHandleW(null()) };
    for (class, proc) in [
        (
            WINDOW_CLASS,
            Some(window_proc as unsafe extern "system" fn(_, _, _, _) -> _),
        ),
        (GRAPH_CLASS, Some(graph_proc)),
    ] {
        let mut wc: WNDCLASSEXW = unsafe { zeroed() };
        let name = wide(class);
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.hInstance = module;
        wc.lpszClassName = name.as_ptr();
        wc.lpfnWndProc = proc;
        wc.hCursor = unsafe { LoadCursorW(0, IDC_ARROW) };
        wc.hbrBackground = unsafe { GetSysColorBrush(COLOR_WINDOW) };
        if unsafe { RegisterClassExW(&wc) } == 0
            && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
        {
            return Err("注册频谱窗口失败".into());
        }
    }
    let mut work: RECT = unsafe { zeroed() };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) };
    let d = unsafe { GetDpiForSystem() }.max(96);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            wide(WINDOW_CLASS).as_ptr(),
            wide(window_title(initial_lang)).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + 16,
            work.top + 16,
            px_scaled(760, d, initial_scale).min((work.right - work.left).max(420)),
            px_scaled(480, d, initial_scale).min((work.bottom - work.top).max(340)),
            0,
            0,
            module,
            state.get().cast(),
        )
    };
    if hwnd == 0 {
        return Err("创建频谱窗口失败".into());
    }
    Ok(NativeWindow { hwnd, state })
}

fn keyboard(hwnd: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    match msg.wParam as u16 {
        x if x == VK_ESCAPE => {
            if is_active_or_paused(hwnd) {
                stop(hwnd, StopReason::User);
            }
            return true;
        }
        x if x == VK_RETURN => {
            let focus = unsafe { GetFocus() };
            if [START, PAUSE, STOP, PULSE, BLOCKS, WAVES, GATE]
                .iter()
                .any(|&id| unsafe { GetDlgItem(hwnd, id) } == focus)
                && unsafe { IsWindowEnabled(focus) } != 0
            {
                unsafe { SendMessageW(focus, BM_CLICK, 0, 0) };
                return true;
            }
        }
        x if x == VK_SPACE => {
            let focus = unsafe { GetFocus() };
            let on_button = [START, PAUSE, STOP, PULSE, BLOCKS, WAVES, GATE]
                .iter()
                .any(|&id| unsafe { GetDlgItem(hwnd, id) } == focus);
            if !on_button {
                if click_if_enabled(hwnd, START) || click_if_enabled(hwnd, PAUSE) {
                    return true;
                }
            }
        }
        0x31 => return click_if_enabled(hwnd, PULSE),
        0x32 => return click_if_enabled(hwnd, BLOCKS),
        0x33 => return click_if_enabled(hwnd, WAVES),
        0x47 => return click_if_enabled(hwnd, GATE),
        0x53 => return click_if_enabled(hwnd, START),
        0x50 => return click_if_enabled(hwnd, PAUSE),
        0x54 => return click_if_enabled(hwnd, STOP),
        _ => {}
    }
    false
}
fn owned_loop(window: &NativeWindow) -> Result<(), String> {
    if !window.alive() {
        return Ok(());
    }
    unsafe {
        (*window.state.get()).owns_loop = true;
    }
    let result = loop {
        let mut msg: MSG = unsafe { zeroed() };
        let got = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if got < 0 {
            break Err("读取频谱窗口消息失败".into());
        }
        if got == 0 {
            if !window.state().quit_posted {
                unsafe { PostQuitMessage(msg.wParam as i32) };
            }
            break Ok(());
        }
        if !keyboard(window.hwnd, &msg) && unsafe { IsDialogMessageW(window.hwnd, &msg) } == 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    };
    unsafe {
        (*window.state.get()).owns_loop = false;
    }
    result
}
pub(super) fn run() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let window = create_window(Arc::new(Wasapi), false)?;
    let mut startup: STARTUPINFOW = unsafe { zeroed() };
    unsafe { GetStartupInfoW(&mut startup) };
    let show = if startup.dwFlags & 1 != 0 {
        match startup.wShowWindow as i32 {
            SW_HIDE => SW_HIDE,
            SW_SHOWMINIMIZED | SW_MINIMIZE | SW_SHOWMINNOACTIVE => SW_SHOWMINNOACTIVE,
            _ => SW_SHOWNOACTIVATE,
        }
    } else {
        SW_SHOWNOACTIVATE
    };
    unsafe { ShowWindow(window.hwnd, show) };
    owned_loop(&window)
}

#[cfg(test)]
mod tests {
    #[test]
    fn synthetic_hidden_native_controls_and_lifecycle() {
        super::verification::exercise().unwrap();
    }
}
