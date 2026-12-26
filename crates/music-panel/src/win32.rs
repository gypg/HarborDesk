//! Native Win32 list, buttons, file picker and event-driven playback polling.

use crate::{
    control_ids as ids,
    lyrics::{LyricsAction, LyricsSession},
    queue::{display_track_title, write_silent_wav, AudioTransport, MusicQueue},
    WINDOW_CLASS,
};
use harbor_app_preferences::{
    runtime::{current_runtime_policy, preferences_changed_message, ThemeSurface},
    ui_kit::{self, PixelBuffer, SkinOptions},
    scale_dip, tr, Language,
};
use harbor_music_lyrics_window::{LyricsWindow, LyricsWindowOptions};
use harbor_music_playback::{Playback, PlaybackEventKind, PlaybackStatus};
use std::{
    cell::{Cell, RefCell},
    fs,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        CreateFontIndirectW, DeleteObject, GetDC, GetDeviceCaps, GetStockObject, InvalidateRect,
        ReleaseDC, UpdateWindow, COLOR_BTNFACE, DEFAULT_GUI_FONT, HBRUSH, HDC, HFONT, LOGPIXELSX,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_DONTADDTORECENT,
            OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
            OPENFILENAMEW,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            GetKeyState, VK_CONTROL, VK_DELETE, VK_L, VK_LEFT, VK_O, VK_RETURN, VK_RIGHT, VK_SPACE,
        },
        WindowsAndMessaging::*,
    },
};

#[path = "online.rs"]
mod online;

const TITLE: &str = "HarborDesk · 本地音乐";
const TIMER_POLL: usize = 1;
const POLL_INTERVAL_MS: u32 = 120;
const PLAY_STUDIO_TRACK: u32 = WM_APP + 0x4d2;
static STUDIO_PANEL: std::sync::Mutex<Option<(HWND, Option<String>)>> = std::sync::Mutex::new(None);
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_TABSTOP_STYLE: u32 = 0x0001_0000;
const WS_VSCROLL_STYLE: u32 = 0x0020_0000;
const LBS_NOTIFY_STYLE: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT_STYLE: u32 = 0x0100;
const LB_RESETCONTENT_MSG: u32 = 0x0184;
const LB_ADDSTRING_MSG: u32 = 0x0180;
const LB_SETCURSEL_MSG: u32 = 0x0186;
const LB_GETCURSEL_MSG: u32 = 0x0188;
const BTN_PUSHBUTTON_STYLE: u32 = 0x0000;
const STATIC_LEFT_STYLE: u32 = 0x0000;
const WM_DPICHANGED_MSG: u32 = 0x02E0;

fn system_dpi() -> u32 {
    let dc = unsafe { GetDC(0) };
    if dc == 0 {
        return 96;
    }
    let dpi = unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) };
    unsafe { ReleaseDC(0, dc) };
    if dpi >= 72 {
        dpi as u32
    } else {
        96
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

thread_local! {
    static WINDOW: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static MAIN_HWND: Cell<HWND> = const { Cell::new(0) };
    static LYRICS: RefCell<Option<LyricsSurface>> = const { RefCell::new(None) };
}

struct LyricsSurface {
    window: LyricsWindow,
    session: LyricsSession,
    generation: u64,
}

struct SystemFont(HFONT);
impl SystemFont {
    fn for_dpi_and_scale(dpi: u32, interface_scale: u16) -> Self {
        let mut metrics: NONCLIENTMETRICSW = unsafe { zeroed() };
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        if unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
                0,
            )
        } != 0
        {
            let base_dpi = system_dpi().max(96) as i64;
            let target_dpi = dpi.max(72) as i64;
            let scale = interface_scale.clamp(75, 200) as i64;
            if metrics.lfMessageFont.lfHeight != 0 && (target_dpi != base_dpi || scale != 100) {
                let scaled = (metrics.lfMessageFont.lfHeight as i64 * target_dpi * scale)
                    / (base_dpi * 100);
                metrics.lfMessageFont.lfHeight = if scaled == 0 {
                    metrics.lfMessageFont.lfHeight.signum()
                } else {
                    scaled as i32
                };
            }
            Self(unsafe { CreateFontIndirectW(&metrics.lfMessageFont) })
        } else {
            Self(0)
        }
    }
    fn handle(&self) -> HFONT {
        if self.0 != 0 {
            self.0
        } else {
            unsafe { GetStockObject(DEFAULT_GUI_FONT) }
        }
    }
}
impl Drop for SystemFont {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { DeleteObject(self.0) };
        }
    }
}

struct Widget {
    font: SystemFont,
    dpi: u32,
    theme: ThemeSurface,
    media: crate::smtc::MediaControls,
    displayed: Vec<harbor_music_library::Track>,
    queue: MusicQueue<NativeTransport>,
    test_mode: bool,
}

fn window_title(lang: Language) -> &'static str {
    tr(lang, TITLE, "HarborDesk · 本機音樂", "HarborDesk · Local Music")
}

fn apply_localized_captions(hwnd: HWND, lang: Language) {
    unsafe {
        SetWindowTextW(hwnd, wide(window_title(lang)).as_ptr());
    }
    set_text(hwnd, ids::QUEUE_LABEL, tr(lang, "播放队列", "播放佇列", "Queue"));
    set_text(hwnd, ids::NOW_PLAYING_LABEL, tr(lang, "当前曲目：", "目前曲目：", "Now Playing:"));
    set_text(hwnd, ids::REFRESH, tr(lang, "刷新队列", "重新整理佇列", "Refresh"));
    set_text(hwnd, ids::ADD_FILES, tr(lang, "添加音乐…", "新增音樂…", "Add Music..."));
    set_text(hwnd, ids::REMOVE, tr(lang, "从队列移除", "從佇列移除", "Remove"));
    set_text(hwnd, ids::PLAY, tr(lang, "播放选中曲目", "播放選取曲目", "Play Selected"));
    set_text(hwnd, ids::PAUSE_RESUME, tr(lang, "暂停 / 恢复", "暫停 / 繼續", "Pause / Resume"));
    set_text(hwnd, ids::PREVIOUS, tr(lang, "上一曲", "上一首", "Previous"));
    set_text(hwnd, ids::NEXT, tr(lang, "下一曲", "下一首", "Next"));
    set_text(hwnd, ids::DESKTOP_LYRICS, tr(lang, "桌面歌词", "桌面歌詞", "Lyrics"));
    set_text(hwnd, ids::STOP, tr(lang, "停止", "停止", "Stop"));
}

fn apply_widget_font(hwnd: HWND) {
    let font = with_widget(|widget| widget.font.handle()).unwrap_or(0);
    if font == 0 {
        return;
    }
    for id in ids::QUEUE..=ids::STOP {
        let ctrl = child(hwnd, id);
        if ctrl != 0 {
            unsafe { SendMessageW(ctrl, WM_SETFONT, font as usize, 1) };
        }
    }
    online::apply_font(hwnd, font);
}

fn replace_widget_font(hwnd: HWND, dpi: u32) {
    let old_font = with_widget(|widget| {
        widget.dpi = dpi;
        let next = SystemFont::for_dpi_and_scale(dpi, widget.theme.interface_scale());
        std::mem::replace(&mut widget.font, next)
    });
    apply_widget_font(hwnd);
    // Keep the previous HFONT alive until every local and online child control
    // has switched to the replacement via WM_SETFONT.
    drop(old_font);
}

fn reload_preferences(hwnd: HWND) {
    let dpi = current_dpi(hwnd);
    let (lang, old_font) = with_widget(|widget| {
        let _ = widget.theme.reload_from_env();
        widget.dpi = dpi;
        let next = SystemFont::for_dpi_and_scale(dpi, widget.theme.interface_scale());
        let prev = std::mem::replace(&mut widget.font, next);
        (widget.theme.language(), Some(prev))
    })
    .unwrap_or((Language::SimplifiedChinese, None));
    apply_widget_font(hwnd);
    drop(old_font);
    apply_localized_captions(hwnd, lang);
    apply_skin(hwnd);
    layout_controls(hwnd);
    update_timer(hwnd);
    unsafe { InvalidateRect(hwnd, null(), 1) };
}

fn apply_skin(hwnd: HWND) {
    let Some(palette) = with_widget(|widget| widget.theme.palette()) else {
        return;
    };
    let opts = SkinOptions {
        primary_ids: &[control_id(ids::PLAY)],
        tonal_ids: &[control_id(ids::PAUSE_RESUME), control_id(ids::DESKTOP_LYRICS)],
        danger_ids: &[],
        control_bg: None,
        card_child_ids: &[],
    };
    ui_kit::skin_window(hwnd, palette, &opts);
}

struct NativeTransport {
    player: Playback,
    activity: ActivityBridge,
    settings:Option<harbor_online_music::settings::Settings>,
    pending_stream:Option<PendingStream>,
    stream_detail:Option<String>,
}
struct PendingStream {cancel:harbor_online_music::Cancel,rx:std::sync::mpsc::Receiver<Result<harbor_online_music::stream::Prepared,harbor_online_music::Error>>}

impl NativeTransport {
    fn new(profile_dir: Option<&Path>) -> Result<Self, String> {
        let activity = ActivityBridge::new(profile_dir);
        Playback::new()
            .map(|player| Self { player, activity,settings:online::settings(),pending_stream:None,stream_detail:None })
            .map_err(|error| format!("启动 Windows 音频服务失败：{error}"))
    }
}

struct ActivityBridge {
    publisher: Option<harbor_activity_island::MusicPublisher>,
    registration: Option<harbor_activity_island::MusicRegistration>,
    title: Option<String>,
    ended: u64,
    warning: Option<String>,
}
impl ActivityBridge {
    fn new(profile_dir: Option<&Path>) -> Self {
        use harbor_activity_island::{MusicPublisher, MusicRegistration, Profile};
        let create = || -> Result<_, String> {
            let profile = match profile_dir {
                Some(p) => Profile::open_in(
                    p.parent()
                        .ok_or("音乐 profile 缺少父目录")?
                        .join("ActivityIsland"),
                )?,
                None => Profile::default_profile()?,
            };
            let publisher = MusicPublisher::new(&profile).map_err(|e| e.to_string())?;
            let registration = MusicRegistration::new(&profile, &publisher.binding())
                .map_err(|e| format!("音乐活动源：{e}"))?;
            Ok((publisher, registration))
        };
        let (publisher, registration, warning) = match create() {
            Ok((publisher, registration)) => (Some(publisher), Some(registration), None),
            Err(issue) => (None, None, Some(format!("活动小岛状态不可发布：{issue}"))),
        };
        Self {
            publisher,
            registration,
            title: None,
            ended: 0,
            warning,
        }
    }
    fn sample(&mut self, player: &mut Playback) {
        use harbor_activity_island::{MusicSnapshot, MusicState};
        let Some(publisher) = self.publisher.as_mut() else {
            return;
        };
        let state = match player.status() {
            PlaybackStatus::Empty => MusicState::Idle,
            PlaybackStatus::Loading => MusicState::Loading,
            PlaybackStatus::Ready => MusicState::Ready,
            PlaybackStatus::Playing => MusicState::Playing,
            PlaybackStatus::Paused => MusicState::Paused,
            PlaybackStatus::Stopped => MusicState::Stopped,
            PlaybackStatus::Ended => MusicState::Ended,
            PlaybackStatus::Failed => MusicState::Failed,
        };
        let sample = if state == MusicState::Idle {
            MusicSnapshot::idle()
        } else {
            let progress = if matches!(state, MusicState::Loading | MusicState::Failed) {
                None
            } else {
                player.progress().ok()
            };
            MusicSnapshot {
                version: 1,
                generation: player.generation().max(1),
                state,
                title: self.title.clone(),
                position_ms: progress.map(|p| p.position.as_millis() as u64),
                duration_ms: progress
                    .and_then(|p| p.duration)
                    .map(|d| d.as_millis() as u64),
            }
        };
        self.warning = publisher
            .publish(sample)
            .err()
            .map(|e| format!("活动小岛状态不可发布：{e}"));
    }
}

impl AudioTransport for NativeTransport {
    fn open(&mut self, path: &Path) -> Result<(), String> {
        if path.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("hstream")) {
            self.close();
            let entry=harbor_online_music::stream::Entry::load(path).map_err(|e|e.to_string())?;
            let client=self.settings.as_ref().ok_or("online-settings-required")?.client(&entry.provider).map_err(|e|e.to_string())?;
            self.activity.title=Some(entry.track.title.clone());
            let cache_warning=match client.cached_stream(&entry,path){
                Ok(Some(cached))=>{
                    self.stream_detail=Some(format!("已恢复校验通过的同账户流式缓存（请求 {}）",entry.quality.wire()));
                    self.player.open(cached).map_err(|e|e.to_string())?;
                    self.activity.sample(&mut self.player);
                    return Ok(());
                }
                Ok(None)=>None,Err(e)=>Some(e.to_string()),
            };
            let cancel=harbor_online_music::Cancel::default();let worker=cancel.clone();
            let path=path.to_owned();let (tx,rx)=std::sync::mpsc::channel();
            std::thread::Builder::new().name("HarborMusic50StreamResolve".into()).spawn(move||{let _=tx.send(client.open_stream(&entry,&path,&worker));}).map_err(|e|e.to_string())?;
            self.pending_stream=Some(PendingStream{cancel,rx});
            self.stream_detail=Some(cache_warning.map(|e|format!("{e}；重新解析流式源")).unwrap_or_else(||"流式解析中".into()));return Ok(());
        }
        let meta=path.with_extension("online-v1.json");
        if meta.is_file(){
            let cached=harbor_online_music::Cached::load(&meta).map_err(|e|e.to_string())?;
            let client=self.settings.as_ref().ok_or("online-settings-required")?.client(&cached.provider).map_err(|e|e.to_string())?;
            client.verify_cached(&cached,path).map_err(|e|e.to_string())?;
        }
        self.activity.title = Some(
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect(),
        );
        self.player.open(path).map_err(|e| e.to_string())?;
        self.activity.sample(&mut self.player);
        Ok(())
    }
    fn play(&mut self) -> Result<(), String> {
        self.player.play().map_err(|e| e.to_string())?;
        self.activity.sample(&mut self.player);
        Ok(())
    }
    fn pause(&mut self) -> Result<(), String> {
        self.player.pause().map_err(|e| e.to_string())?;
        self.activity.sample(&mut self.player);
        Ok(())
    }
    fn resume(&mut self) -> Result<(), String> {
        self.player.resume().map_err(|e| e.to_string())?;
        self.activity.sample(&mut self.player);
        Ok(())
    }
    fn stop(&mut self) -> Result<(), String> {
        self.player.stop().map_err(|e| e.to_string())?;
        self.activity.sample(&mut self.player);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<PlaybackEventKind>, String> {
        if let Some(p)=self.pending_stream.as_ref() {
            let answer=match p.rx.try_recv(){
                Ok(a)=>Some(a),Err(std::sync::mpsc::TryRecvError::Empty)=>None,
                Err(_)=>{self.pending_stream.take();return Ok(Some(PlaybackEventKind::Failed("stream-worker-disconnected".into())));}
            };
            if let Some(answer)=answer {
                self.pending_stream.take();
                match answer {
                    Ok(prepared)=>{
                        self.stream_detail=Some(format!("流式：请求 {}，实际 {}；{}",prepared.requested.wire(),prepared.actual.wire(),prepared.lyric_warning.as_deref().unwrap_or("歌词就绪")));
                        if let Err(e)=self.player.open_stream(prepared.source){return Ok(Some(PlaybackEventKind::Failed(e.to_string())));}
                    },
                    Err(e)=>{self.stream_detail=Some(e.to_string());return Ok(Some(PlaybackEventKind::Failed(e.to_string())));}
                }
            }else{return Ok(None);}
        }
        let event = self.player.poll().map_err(|e| e.to_string())?;
        if let Some(ref e) = event {
            if matches!(e.kind, PlaybackEventKind::Ended) {
                self.activity.ended += 1;
            }
            self.activity.sample(&mut self.player);
        }
        Ok(event.map(|e| e.kind))
    }
    fn status(&self) -> PlaybackStatus {
        if self.pending_stream.is_some(){return PlaybackStatus::Loading;}
        self.player.status()
    }
    fn position_ms(&mut self) -> Option<u64> {
        self.player.position_ms()
    }
    fn activity_ended(&self) -> u64 {
        self.activity.ended
    }
    fn activity_warning(&self) -> Option<&str> {
        self.activity.warning.as_deref()
    }
    fn stream_evidence(&self)->Option<serde_json::Value>{
        if self.pending_stream.is_none()&&self.stream_detail.is_none(){return None;}
        Some(serde_json::json!({"pending":self.pending_stream.is_some(),"detail":self.stream_detail,"ranges":self.player.stream_stats()}))
    }
    fn close(&mut self) {
        if let Some(p)=self.pending_stream.take(){p.cancel.cancel();}
        self.stream_detail=None;
        self.player.close();
        self.activity.sample(&mut self.player);
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn control_id(value: u32) -> i32 {
    value as i32
}

fn with_widget<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    WINDOW.with(|slot| slot.borrow_mut().as_mut().map(f))
}

// USER32 calls may synchronously enter either window procedure. Move the
// owner out of TLS for those calls so no RefCell borrow spans a callback.
fn with_lyrics<R>(hwnd: HWND, f: impl FnOnce(&mut LyricsSurface) -> R) -> Option<R> {
    let mut surface = LYRICS.with(|slot| slot.borrow_mut().take())?;
    let result = f(&mut surface);
    if MAIN_HWND.with(Cell::get) == hwnd && unsafe { IsWindow(hwnd) } != 0 {
        LYRICS.with(|slot| *slot.borrow_mut() = Some(surface));
    }
    Some(result)
}

fn close_lyrics(hwnd: HWND) {
    with_lyrics(hwnd, |surface| {
        let _ = surface.window.close();
        surface.session.dismiss();
    });
}

fn toggle_lyrics(hwnd: HWND) -> Result<(), String> {
    let mut surface = match LYRICS.with(|slot| slot.borrow_mut().take()) {
        Some(surface) => surface,
        None => {
            let test_mode = with_widget(|widget| widget.test_mode).unwrap_or(false);
            let mut options = LyricsWindowOptions::default();
            if test_mode {
                options.left = -32_000;
                options.top = -32_000;
            }
            LyricsSurface {
                window: LyricsWindow::new(hwnd, options).map_err(|error| error.to_string())?,
                session: LyricsSession::with_online_fallback(!test_mode),
                generation: 0,
            }
        }
    };
    let result = if surface.window.is_visible() {
        surface.session.dismiss();
        surface.window.close()
    } else {
        let (track, generation) = with_widget(|widget| {
            let track = widget
                .queue
                .active_id()
                .and_then(|id| widget.queue.tracks().iter().find(|track| track.id() == id))
                .map(|track| (track.id().to_owned(), track.path().to_owned()));
            (track, widget.queue.playback_generation())
        })
        .ok_or("音乐窗口已关闭")?;
        surface.session.open(
            track
                .as_ref()
                .map(|(id, path)| (id.as_str(), path.as_path())),
        );
        surface.generation = generation;
        surface.window.show()
    };
    if MAIN_HWND.with(Cell::get) == hwnd && unsafe { IsWindow(hwnd) } != 0 {
        LYRICS.with(|slot| *slot.borrow_mut() = Some(surface));
    }
    result.map_err(|error| error.to_string())?;
    update_lyrics(hwnd);
    Ok(())
}

fn update_lyrics(hwnd: HWND) {
    let result = with_lyrics(hwnd, |surface| {
        let Some((same_track, status)) = with_widget(|widget| {
            (
                surface.session.follows(widget.queue.active_id())
                    && surface.generation == widget.queue.playback_generation(),
                widget.queue.playback_status(),
            )
        }) else {
            return Ok(());
        };
        let action =
            surface
                .session
                .update(surface.window.is_visible(), same_track, status, || {
                    with_widget(|widget| widget.queue.position_ms()).flatten()
                });
        match action {
            LyricsAction::Unchanged => Ok(()),
            LyricsAction::Close => surface.window.close(),
            LyricsAction::Update(update) => surface.window.update(update).map(|_| ()),
        }
    });
    if let Some(Err(error)) = result {
        close_lyrics(hwnd);
        with_widget(|widget| widget.queue.show_error(format!("桌面歌词：{error}")));
        update_status(hwnd);
    }
}

fn create_control(
    parent: HWND,
    class_name: &str,
    caption: &str,
    id: u32,
    style: u32,
) -> Result<HWND, String> {
    let class_name = wide(class_name);
    let caption = wide(caption);
    let handle = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            caption.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            parent,
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if handle == 0 {
        Err(format!(
            "创建音乐面板控件 {id:#x} 失败：{}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(handle)
    }
}

fn add_button(parent: HWND, text: &str, id: u32) -> Result<HWND, String> {
    create_control(
        parent,
        "BUTTON",
        text,
        id,
        BTN_PUSHBUTTON_STYLE | WS_TABSTOP_STYLE,
    )
}

fn create_controls(hwnd: HWND) -> Result<(), String> {
    create_control(
        hwnd,
        "STATIC",
        "播放队列",
        ids::QUEUE_LABEL,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "STATIC",
        "当前曲目：",
        ids::NOW_PLAYING_LABEL,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "STATIC",
        "暂无播放",
        ids::NOW_PLAYING,
        STATIC_LEFT_STYLE,
    )?;
    create_control(
        hwnd,
        "LISTBOX",
        "",
        ids::QUEUE,
        LBS_NOTIFY_STYLE | LBS_NOINTEGRALHEIGHT_STYLE | WS_VSCROLL_STYLE | WS_TABSTOP_STYLE,
    )?;
    add_button(hwnd, "刷新队列", ids::REFRESH)?;
    add_button(hwnd, "添加音乐…", ids::ADD_FILES)?;
    add_button(hwnd, "从队列移除", ids::REMOVE)?;
    add_button(hwnd, "播放选中曲目", ids::PLAY)?;
    add_button(hwnd, "暂停 / 恢复", ids::PAUSE_RESUME)?;
    add_button(hwnd, "上一曲", ids::PREVIOUS)?;
    add_button(hwnd, "下一曲", ids::NEXT)?;
    add_button(hwnd, "桌面歌词", ids::DESKTOP_LYRICS)?;
    add_button(hwnd, "停止", ids::STOP)?;
    create_control(hwnd, "STATIC", "", ids::STATUS, STATIC_LEFT_STYLE)?;
    online::create(hwnd)?;
    let dpi = current_dpi(hwnd);
    let lang = with_widget(|widget| widget.theme.language()).unwrap_or(Language::SimplifiedChinese);
    let need_recreate = with_widget(|widget| widget.dpi != dpi).unwrap_or(false);
    if need_recreate {
        replace_widget_font(hwnd, dpi);
    } else {
        apply_widget_font(hwnd);
    }
    apply_localized_captions(hwnd, lang);
    layout_controls(hwnd);
    refresh_list(hwnd);
    update_status(hwnd);
    update_timer(hwnd);
    apply_skin(hwnd);
    Ok(())
}

fn child(hwnd: HWND, id: u32) -> HWND {
    unsafe { GetDlgItem(hwnd, control_id(id)) }
}

fn move_child(hwnd: HWND, id: u32, x: i32, y: i32, width: i32, height: i32) {
    let target = child(hwnd, id);
    if target != 0 {
        unsafe { MoveWindow(target, x, y, width.max(1), height.max(1), 1) };
    }
}

fn layout_controls(hwnd: HWND) {
    let mut rect: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let (dpi, interface_scale) = with_widget(|widget| {
        let dpi = if widget.dpi >= 72 {
            widget.dpi
        } else {
            current_dpi(hwnd)
        };
        (dpi, widget.theme.interface_scale())
    })
    .unwrap_or_else(|| (current_dpi(hwnd), 100));
    let s = |dip: i32| scale_dip(dip, dpi, interface_scale);
    let width = (rect.right - rect.left).max(s(480));
    let height = (rect.bottom - rect.top).max(s(340));
    let margin = s(20);
    let inner_width = (width - margin * 2).max(s(240));
    let queue_label_w = s(150);
    let now_label_w = s(85);
    let stop_w = s(100);
    move_child(hwnd, ids::QUEUE_LABEL, margin, s(12), queue_label_w, s(24));
    move_child(
        hwnd,
        ids::NOW_PLAYING_LABEL,
        margin + queue_label_w,
        s(13),
        now_label_w,
        s(22),
    );
    move_child(
        hwnd,
        ids::NOW_PLAYING,
        margin + queue_label_w + now_label_w,
        s(13),
        (inner_width - queue_label_w - now_label_w - stop_w - s(20)).max(s(40)),
        s(22),
    );
    move_child(
        hwnd,
        ids::QUEUE,
        margin,
        s(44),
        inner_width,
        (height - s(164)).max(s(40)),
    );

    let gap = s(10);
    let button_width = ((inner_width - gap * 3) / 4).max(s(60));
    let button_h = s(34);
    let row_one_y = height - s(108);
    let row_two_y = height - s(64);
    for (position, id) in [ids::REFRESH, ids::ADD_FILES, ids::REMOVE, ids::PLAY]
        .into_iter()
        .enumerate()
    {
        move_child(
            hwnd,
            id,
            margin + position as i32 * (button_width + gap),
            row_one_y,
            button_width,
            button_h,
        );
    }
    for (position, id) in [
        ids::PAUSE_RESUME,
        ids::PREVIOUS,
        ids::NEXT,
        ids::DESKTOP_LYRICS,
    ]
    .into_iter()
    .enumerate()
    {
        move_child(
            hwnd,
            id,
            margin + position as i32 * (button_width + gap),
            row_two_y,
            button_width,
            button_h,
        );
    }
    move_child(hwnd, ids::STOP, width - margin - stop_w, s(8), stop_w, s(28));
    move_child(hwnd, ids::STATUS, margin, height - s(26), inner_width, s(20));
    online::layout(hwnd, width, height, dpi, interface_scale);
}

fn set_text(hwnd: HWND, id: u32, text: &str) {
    let target = child(hwnd, id);
    if target != 0 {
        let text = wide(text);
        unsafe { SetWindowTextW(target, text.as_ptr()) };
    }
}

fn refresh_list(hwnd: HWND) {
    let list = child(hwnd, ids::QUEUE);
    if list == 0 {
        return;
    }
    // Keep the scroll anchor on explicit refresh. During ordinary playback there are no list messages.
    let top = unsafe { SendMessageW(list, 0x018e, 0, 0) }; // LB_GETTOPINDEX
    let Some((labels, selected, anchor)) = with_widget(|widget| {
        let tracks = widget.queue.tracks();
        let selected = tracks
            .iter()
            .position(|t| Some(t.id()) == widget.queue.selected_id());
        if tracks == widget.displayed.as_slice() {
            return (None, selected, None);
        }
        let anchor = usize::try_from(top)
            .ok()
            .and_then(|i| widget.displayed.get(i))
            .and_then(|old| tracks.iter().position(|t| old.id() == t.id()));
        let mut counts = std::collections::HashMap::new();
        for t in tracks {
            *counts
                .entry(t.title().to_ascii_lowercase())
                .or_insert(0usize) += 1;
        }
        let labels: Vec<String> = tracks
            .iter()
            .map(|t| {
                if counts[&t.title().to_ascii_lowercase()] == 1 {
                    return t.title().to_owned();
                }
                let parent = t
                    .path()
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("本地目录");
                format!("{} — {}", t.title(), parent)
            })
            .collect();
        widget.displayed = tracks.to_vec();
        (Some(labels), selected, anchor)
    }) else {
        return;
    };
    if let Some(labels) = labels {
        unsafe { SendMessageW(list, LB_RESETCONTENT_MSG, 0, 0) };
        for label in labels {
            let text = wide(&label);
            unsafe { SendMessageW(list, LB_ADDSTRING_MSG, 0, text.as_ptr() as LPARAM) };
        }
    }
    let selected = selected.map_or(-1, |i| i as isize);
    if unsafe { SendMessageW(list, LB_GETCURSEL_MSG, 0, 0) } != selected {
        unsafe { SendMessageW(list, LB_SETCURSEL_MSG, selected as usize, 0) };
    }
    if let Some(row) = anchor {
        unsafe { SendMessageW(list, 0x0197, row, 0) };
    } // LB_SETTOPINDEX
}

fn update_status(hwnd: HWND) {
    let status = with_widget(|widget| {
        if !widget.test_mode {
            widget.media.sync(hwnd, &widget.queue);
        }
        let active = widget
            .queue
            .active_id()
            .and_then(|id| widget.queue.tracks().iter().find(|track| track.id() == id))
            .map(|track| display_track_title(track, widget.queue.tracks()))
            .unwrap_or_else(|| "暂无播放".into());
        let mut status = match widget.media.warning() {
            Some(warning) => format!("{}　{warning}", widget.queue.status_text()),
            None => widget.queue.status_text().to_owned(),
        };
        if let Some(warning) = widget.queue.activity_warning() {
            status.push_str("　");
            status.push_str(warning);
        }
        if let Some(s)=widget.queue.stream_evidence().and_then(|v|v["detail"].as_str().map(str::to_owned)){status.push_str("　");status.push_str(&s);}
        (status, active)
    });
    if let Some((status, active)) = status {
        set_text(hwnd, ids::STATUS, &status);
        set_text(hwnd, ids::NOW_PLAYING, &active);
    }
}

fn update_timer(hwnd: HWND) {
    unsafe { KillTimer(hwnd, TIMER_POLL) };
    let (polling, interval) = with_widget(|widget| {
        let policy = current_runtime_policy(widget.theme.preferences());
        let ms = if policy.pause_background_effects {
            300
        } else if policy.balanced {
            200
        } else {
            POLL_INTERVAL_MS
        };
        (widget.queue.needs_poll(), ms)
    })
    .unwrap_or((false, POLL_INTERVAL_MS));
    if polling && unsafe { SetTimer(hwnd, TIMER_POLL, interval, None) } == 0 {
        with_widget(|widget| {
            widget
                .queue
                .show_error("无法启动播放事件计时器；请重试播放。");
            widget.queue.close();
        });
        update_status(hwnd);
    }
}

fn update_controls(hwnd: HWND) {
    refresh_list(hwnd);
    update_status(hwnd);
    update_timer(hwnd);
    update_lyrics(hwnd);
    online::record(hwnd, "controls-updated");
}

fn parse_file_dialog_buffer(buffer: &[u16]) -> Vec<PathBuf> {
    let fields: Vec<Vec<u16>> = buffer
        .split(|unit| *unit == 0)
        .take_while(|field| !field.is_empty())
        .map(<[u16]>::to_vec)
        .collect();
    if fields.len() == 1 {
        return vec![PathBuf::from(std::ffi::OsString::from_wide(&fields[0]))];
    }
    if fields.len() < 2 {
        return Vec::new();
    }
    let directory = PathBuf::from(std::ffi::OsString::from_wide(&fields[0]));
    fields[1..]
        .iter()
        .map(|name| directory.join(std::ffi::OsString::from_wide(name)))
        .collect()
}

pub fn choose_files(hwnd: HWND) -> Result<Option<Vec<PathBuf>>, String> {
    let mut buffer = vec![0u16; 65_536];
    let filter = wide(
        "音频文件\0*.mp3;*.m4a;*.m4b;*.aac;*.flac;*.wav;*.wave;*.ogg;*.oga;*.opus;*.wma;*.aif;*.aiff;*.alac;*.amr\0所有文件\0*.*\0\0",
    );
    let title = wide("添加本地音乐文件到播放队列");
    let mut dialog: OPENFILENAMEW = unsafe { zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = hwnd;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_EXPLORER
        | OFN_ALLOWMULTISELECT
        | OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_HIDEREADONLY
        | OFN_NOCHANGEDIR
        | OFN_DONTADDTORECENT;
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("打开音乐文件选择器失败：{error:#x}"))
        };
    }
    let paths = parse_file_dialog_buffer(&buffer);
    Ok((!paths.is_empty()).then_some(paths))
}

fn selected_list_index(hwnd: HWND) -> Option<usize> {
    let index = unsafe { SendMessageW(child(hwnd, ids::QUEUE), LB_GETCURSEL_MSG, 0, 0) };
    (index >= 0).then_some(index as usize)
}

fn select_list_index(hwnd: HWND) {
    if let Some(index) = selected_list_index(hwnd) {
        with_widget(|widget| {
            if let Err(error) = widget.queue.select_index(index) {
                widget.queue.show_error(error);
            }
        });
        update_status(hwnd);
    }
}

fn add_selected_files(hwnd: HWND) {
    match choose_files(hwnd) {
        Ok(Some(paths)) => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.add_files(paths) {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        Ok(None) => {}
        Err(error) => {
            with_widget(|widget| widget.queue.show_error(error));
            update_status(hwnd);
        }
    }
}

fn command(hwnd: HWND, id: u32) -> bool {
    match id {
        ids::STOP => {
            with_widget(|widget| {
                if let Err(e) = widget.queue.stop() {
                    widget.queue.show_error(e);
                }
            });
            update_controls(hwnd);
        }
        ids::REFRESH => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.refresh() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::ADD_FILES => add_selected_files(hwnd),
        ids::REMOVE => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.remove_selected() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PLAY => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.play_selected() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PAUSE_RESUME => {
            with_widget(|widget| {
                if let Err(error) = widget.queue.toggle_pause() {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::PREVIOUS | ids::NEXT => {
            with_widget(|widget| {
                let result = if id == ids::PREVIOUS {
                    widget.queue.previous()
                } else {
                    widget.queue.next()
                };
                if let Err(error) = result {
                    widget.queue.show_error(error);
                }
            });
            update_controls(hwnd);
        }
        ids::DESKTOP_LYRICS => {
            if let Err(error) = toggle_lyrics(hwnd) {
                with_widget(|widget| widget.queue.show_error(format!("桌面歌词：{error}")));
                update_status(hwnd);
            }
        }
        _ => return false,
    }
    true
}

fn is_descendant_or_owner(hwnd: HWND, target: HWND) -> bool {
    target == hwnd || (target != 0 && unsafe { IsChild(hwnd, target) } != 0)
}

fn keyboard_action(hwnd: HWND, target: HWND, key: WPARAM) -> bool {
    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
    keyboard_action_with_ctrl(hwnd, target, key, ctrl)
}

fn keyboard_action_with_ctrl(hwnd: HWND, target: HWND, key: WPARAM, ctrl: bool) -> bool {
    let lyrics_target = LYRICS.with(|slot| {
        slot.borrow().as_ref().is_some_and(|surface| {
            surface.window.is_visible()
                && is_descendant_or_owner(surface.window.native_handle(), target)
        })
    });
    if !is_descendant_or_owner(hwnd, target) && !lyrics_target {
        return false;
    }
    if ctrl {
        match key as u16 {
            VK_L => return command(hwnd, ids::DESKTOP_LYRICS),
            VK_O => return command(hwnd, ids::ADD_FILES),
            VK_LEFT => return command(hwnd, ids::PREVIOUS),
            VK_RIGHT => return command(hwnd, ids::NEXT),
            VK_SPACE => return command(hwnd, ids::PAUSE_RESUME),
            _ => {}
        }
    }
    if target == child(hwnd, ids::QUEUE) {
        match key as u16 {
            VK_RETURN => return command(hwnd, ids::PLAY),
            VK_DELETE => return command(hwnd, ids::REMOVE),
            _ => {}
        }
    }
    if target == child(hwnd, ids::DESKTOP_LYRICS) && matches!(key as u16, VK_RETURN | VK_SPACE) {
        return command(hwnd, ids::DESKTOP_LYRICS);
    }
    if target == child(hwnd, ids::STOP) && matches!(key as u16, VK_RETURN | VK_SPACE) {
        return command(hwnd, ids::STOP);
    }
    false
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => match create_controls(hwnd) {
            Ok(()) => 0,
            Err(error) => {
                with_widget(|widget| widget.queue.show_error(error));
                -1
            }
        },
        WM_GETMINMAXINFO if lparam != 0 => {
            let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            let (dpi, interface_scale) = with_widget(|widget| {
                let dpi = if widget.dpi >= 72 {
                    widget.dpi
                } else {
                    current_dpi(hwnd)
                };
                (dpi, widget.theme.interface_scale())
            })
            .unwrap_or_else(|| (current_dpi(hwnd), 100));
            let mut min = RECT {
                left: 0,
                top: 0,
                right: scale_dip(520, dpi, interface_scale),
                bottom: scale_dip(if online::enabled() { 650 } else { 350 }, dpi, interface_scale),
            };
            unsafe { AdjustWindowRectEx(&mut min, WS_OVERLAPPEDWINDOW, 0, WS_EX_APPWINDOW) };
            limits.ptMinTrackSize.x = min.right - min.left;
            limits.ptMinTrackSize.y = min.bottom - min.top;
            0
        }
        WM_DPICHANGED_MSG => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            if new_dpi >= 72 {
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
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                replace_widget_font(hwnd, new_dpi);
                layout_controls(hwnd);
                unsafe { InvalidateRect(hwnd, null(), 1) };
            }
            0
        }
        WM_SIZE => {
            layout_controls(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wparam as u32) & 0xffff;
            let notification = ((wparam as u32) >> 16) & 0xffff;
            if notification == 1 && online::selection(hwnd,id) { return 0; }
            if notification == 0 && online::command(hwnd, id) {
                return 0;
            }
            if id == 5892 && notification == 2 {
                online::command(hwnd, 5895);
                return 0;
            }
            if id == ids::QUEUE && notification == 1 {
                select_list_index(hwnd);
            } else if notification == 0 && command(hwnd, id) {
                return 0;
            }
            0
        }
        WM_TIMER if wparam == online::TIMER => {
            online::poll(hwnd);
            0
        }
        WM_TIMER if wparam == TIMER_POLL => {
            let (polling, changed) = with_widget(|widget| {
                let changed = if widget.queue.needs_poll() {
                    widget.queue.poll_changed().unwrap_or_else(|error| {
                        widget.queue.show_error(error);
                        widget.queue.close();
                        true
                    })
                } else {
                    false
                };
                (widget.queue.needs_poll(), changed)
            })
            .unwrap_or((false, false));
            if !polling {
                unsafe { KillTimer(hwnd, TIMER_POLL) };
            }
            if changed {
                refresh_list(hwnd);
                update_status(hwnd);
            }
            update_lyrics(hwnd);
            let pause_visual = with_widget(|widget| {
                current_runtime_policy(widget.theme.preferences()).pause_background_effects
            })
            .unwrap_or(false);
            if !pause_visual {
                online::visual_tick();
            }
            online::record(hwnd, "tick");
            0
        }
        WM_ERASEBKGND => {
            with_widget(|widget| {
                let mut r: RECT = unsafe { zeroed() };
                unsafe { GetClientRect(hwnd, &mut r) };
                let w = (r.right - r.left).max(1);
                let h = (r.bottom - r.top).max(1);
                let tokens = widget.theme.tokens();
                let mut buf = PixelBuffer::new(w, h, tokens.canvas);
                let queue = child(hwnd, ids::QUEUE);
                if queue != 0 {
                    let mut qr: RECT = unsafe { zeroed() };
                    if unsafe { GetWindowRect(queue, &mut qr) } != 0 {
                        unsafe {
                            windows_sys::Win32::Graphics::Gdi::MapWindowPoints(
                                0,
                                hwnd,
                                &mut qr as *mut RECT as *mut POINT,
                                2,
                            )
                        };
                        let pad = scale_dip(3, widget.dpi.max(96), widget.theme.interface_scale()) as f32;
                        buf.draw_card(
                            qr.left as f32 - pad,
                            qr.top as f32 - pad,
                            (qr.right - qr.left) as f32 + pad * 2.0,
                            (qr.bottom - qr.top) as f32 + pad * 2.0,
                            scale_dip(10, widget.dpi.max(96), widget.theme.interface_scale()) as f32,
                            &tokens,
                        );
                    }
                }
                ui_kit::present_buffer(wparam as HDC, 0, 0, &buf, |_| {});
                1
            })
            .unwrap_or(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT => {
            let is_input = message == WM_CTLCOLORLISTBOX || message == WM_CTLCOLOREDIT;
            with_widget(|widget| widget.theme.ctl_color(wparam as HDC, is_input))
                .unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, wparam, lparam) })
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            reload_preferences(hwnd);
            0
        }
        m if m == preferences_changed_message() => {
            reload_preferences(hwnd);
            0
        }
        crate::smtc::WAKE => {
            if with_widget(|widget| widget.media.dispatch_one(&mut widget.queue)) == Some(true) {
                update_controls(hwnd);
            }
            0
        }
        harbor_activity_island::MUSIC_ACTION => {
            use harbor_activity_island::MusicAction;
            let handled = with_widget(|widget| {
                let queue = &mut widget.queue;
                let transport = queue.transport();
                if transport.pending_stream.is_some() || transport.activity.registration.is_none() {
                    return false;
                }
                let action = transport.activity.publisher.as_ref().and_then(|source| source.action(wparam, lparam));
                let result = match (action, queue.playback_status()) {
                    (Some(MusicAction::Pause), PlaybackStatus::Playing)
                    | (Some(MusicAction::Resume), PlaybackStatus::Paused) => queue.toggle_pause(),
                    (Some(MusicAction::Next), _) => queue.navigate_playing(true),
                    (Some(MusicAction::Previous), _) => queue.navigate_playing(false),
                    _ => return false,
                };
                if let Err(error) = result {
                    queue.show_error(error);
                }
                true
            });
            if handled == Some(true) {
                update_controls(hwnd);
            }
            0
        }
        PLAY_STUDIO_TRACK => {
            let request = STUDIO_PANEL.lock().unwrap_or_else(|error| error.into_inner())
                .as_mut().filter(|(window, _)| *window == hwnd)
                .and_then(|(_, pending)| pending.take());
            if let Some(id) = request {
                with_widget(|widget| {
                    if let Err(error) = widget.queue.play_by_id(&id) {
                        widget.queue.show_error(format!("无法播放所选曲目，请刷新曲库：{error}"));
                    }
                });
                update_controls(hwnd);
                unsafe {
                    ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
                    SetForegroundWindow(hwnd);
                }
            }
            0
        }
        WM_KEYDOWN if keyboard_action(hwnd, hwnd, wparam) => 0,
        m if m == WM_APP + 0x4d1 => with_widget(|widget| match wparam {
            0 => widget.queue.activity_ended() as isize,
            _ => -1,
        })
        .unwrap_or(-1),
        WM_CLOSE => {
            online::record(hwnd, "WM_CLOSE");
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe { KillTimer(hwnd, TIMER_POLL) };
            let surface = LYRICS.with(|slot| slot.borrow_mut().take());
            drop(surface);
            online::close(hwnd);
            // Take first, then release TLS before COM/decoder teardown can reenter USER32.
            let widget = WINDOW.with(|slot| slot.borrow_mut().take());
            let post_quit = widget.as_ref().is_some_and(|widget| !widget.test_mode);
            if let Some(mut widget) = widget {
                widget.media = Default::default();
                widget.queue.close();
                drop(widget);
            }
            if post_quit {
                unsafe { PostQuitMessage(0) };
            }
            0
        }
        WM_NCDESTROY => {
            online::record(hwnd, "WM_NCDESTROY");
            let widget = WINDOW.with(|slot| slot.borrow_mut().take());
            MAIN_HWND.with(|slot| slot.set(0));
            drop(widget);
            // No Ref/RefMut survives the default procedure, including NC teardown.
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            online::record(hwnd, "DefWindowProc(WM_NCDESTROY)");
            result
        }
        _ => {
            if message == WM_SYSCOMMAND && wparam & 0xfff0 == SC_CLOSE as usize {
                online::record(hwnd, "SC_CLOSE/default");
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
    }
}

fn register_window_class() -> Result<(), String> {
    let class_name = wide(WINDOW_CLASS);
    let module = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module,
        hIcon: 0,
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("注册音乐面板窗口类失败：Win32 {error}"));
        }
    }
    Ok(())
}

fn create_window(
    profile_dir: Option<&Path>,
    test_mode: bool,
    visible: bool,
) -> Result<HWND, String> {
    register_window_class()?;
    let player = NativeTransport::new(profile_dir)?;
    let queue = match profile_dir {
        Some(profile) => MusicQueue::open_in(profile, player)?,
        None => MusicQueue::open_default(player)?,
    };
    let theme = ThemeSurface::from_env();
    let initial_title = window_title(theme.language());
    let initial_dpi = system_dpi();
    let initial_scale = theme.interface_scale();
    let font = SystemFont::for_dpi_and_scale(initial_dpi, initial_scale);
    WINDOW.with(|slot| {
        *slot.borrow_mut() = Some(Widget {
            font,
            dpi: initial_dpi,
            theme,
            media: Default::default(),
            queue,
            test_mode,
            displayed: Vec::new(),
        });
    });
    let class_name = wide(WINDOW_CLASS);
    let title = wide(initial_title);
    let module = unsafe { GetModuleHandleW(null()) };
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let init_w = scale_dip(780, initial_dpi, initial_scale);
    let init_h = scale_dip(if online::enabled() { 800 } else { 560 }, initial_dpi, initial_scale);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            init_w,
            init_h,
            0,
            0,
            module,
            null(),
        )
    };
    if hwnd == 0 {
        WINDOW.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(format!(
            "创建本地音乐窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    MAIN_HWND.with(|slot| slot.set(hwnd));
    with_widget(|widget| {
        if let Some(registration) = &widget.queue.transport().activity.registration {
            if let Err(error) = registration.attach_window(hwnd) {
                widget.queue.show_error(format!("小岛控制不可用：{error}"));
            }
        }
    });
    if let Some(show) = initial_show(visible) {
        unsafe {
            ShowWindow(hwnd, show);
            UpdateWindow(hwnd);
        }
    }
    Ok(hwnd)
}

// The launcher owns the initial visibility and activation contract. In
// particular, SetForegroundWindow can activate *even a hidden* top-level HWND.
// ShowWindow already implements ordinary interactive launch activation.
fn initial_show(visible: bool) -> Option<i32> {
    use windows_sys::Win32::System::Threading::{
        GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    if !visible {
        return None;
    }
    let mut startup: STARTUPINFOW = unsafe { zeroed() };
    unsafe { GetStartupInfoW(&mut startup) };
    let show = if startup.dwFlags & STARTF_USESHOWWINDOW != 0 {
        i32::from(startup.wShowWindow)
    } else {
        SW_SHOW
    };
    (show != SW_HIDE).then_some(show)
}

fn message_loop() -> Result<(), String> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, 0, 0, 0);
            if result == -1 {
                return Err(format!(
                    "本地音乐窗口消息循环失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if result == 0 {
                return Ok(());
            }
            if pre_translate_message(&mut message) {
                continue;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn pre_translate_message(message: &mut MSG) -> bool {
    let window = MAIN_HWND.with(Cell::get);
    if window == 0 {
        return false;
    }
    if message.message == WM_KEYDOWN && keyboard_action(window, message.hwnd, message.wParam) {
        return true;
    }
    if with_lyrics(window, |surface| {
        surface
            .window
            .pre_translate_message(message)
            .unwrap_or(false)
    })
    .unwrap_or(false)
    {
        return true;
    }
    unsafe { IsDialogMessageW(window, message) != 0 }
}

pub fn play_from_studio(id: String) -> Result<(), String> {
    let mut slot = STUDIO_PANEL.lock().unwrap_or_else(|error| error.into_inner());
    if !slot.as_ref().is_some_and(|(window, _)| unsafe { IsWindow(*window) } != 0) {
        let (sender, ready) = std::sync::mpsc::sync_channel(0);
        std::thread::Builder::new().name("harbor-local-music".into()).spawn(move || {
            let result = create_window(None, false, false);
            let window = result.as_ref().ok().copied();
            let received = sender.send(result).is_ok();
            if let Some(hwnd) = window {
                if received {
                    let _ = message_loop();
                }
                if unsafe { IsWindow(hwnd) } != 0 {
                    unsafe { DestroyWindow(hwnd) };
                }
                let mut slot = STUDIO_PANEL.lock().unwrap_or_else(|error| error.into_inner());
                if slot.as_ref().is_some_and(|(window, _)| *window == hwnd) {
                    *slot = None;
                }
            }
        }).map_err(|error| format!("启动音乐面板失败：{error}"))?;
        let hwnd = ready.recv_timeout(std::time::Duration::from_secs(6))
            .map_err(|_| "音乐面板未就绪，请重试")??;
        *slot = Some((hwnd, None));
    }
    let (hwnd, pending) = slot.as_mut().ok_or("音乐面板已关闭")?;
    *pending = Some(id);
    if unsafe { PostMessageW(*hwnd, PLAY_STUDIO_TRACK, 0, 0) } == 0 {
        *pending = None;
        return Err("音乐面板已关闭，请重试".into());
    }
    Ok(())
}

pub(super) fn run() -> Result<(), String> {
    let app_id = wide("HarborDesk.HarborDock.Music");
    // Only this dedicated music process gets the stable Shell grouping identity.
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr())
    };
    let hwnd = create_window(None, false, true)?;
    let result = message_loop();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { DestroyWindow(hwnd) };
    }
    result
}

pub(super) fn self_check() -> Result<(), String> {
    std::thread::Builder::new()
        .name("HarborMusicHiddenCheck".into())
        .spawn(|| {
            // This short-lived worker creates only hidden, synthetic self-check
            // controls. The interactive music window never uses this path.
            if unsafe {
                windows_sys::Win32::UI::Input::Ime::ImmDisableIME(
                    windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                )
            } == 0
            {
                return Err("无法隔离隐藏音乐自检线程的输入法".into());
            }

            self_check_on_hidden_thread()
        })
        .map_err(|error| format!("无法创建隐藏音乐自检线程：{error}"))?
        .join()
        .map_err(|_| "隐藏音乐自检线程意外退出".to_string())?
}

fn self_check_on_hidden_thread() -> Result<(), String> {
    let temp = SelfCheckDir::new()?;
    let profile = temp.0.join("LOCALAPPDATA").join("HarborDesk").join("Music");
    let media_dir = temp.0.join("fixtures");
    fs::create_dir_all(&media_dir).map_err(|error| error.to_string())?;
    let media_path = media_dir.join("keyboard-play.wav");
    let missing_path = media_dir.join("missing.wav");
    let bad_path = media_dir.join("bad.wav");
    let untimed_path = media_dir.join("untimed.wav");
    for path in [&media_path, &missing_path, &bad_path, &untimed_path] {
        crate::queue::write_silent_wav_for(path, 8_000).map_err(|error| error.to_string())?;
    }
    let sidecar = media_path.with_extension("lrc");
    let lrc = "[00:00]第一句\n[00:01.500]第二句\n[00:03.000]第三句";
    fs::write(&sidecar, lrc).map_err(|error| error.to_string())?;
    fs::write(bad_path.with_extension("lrc"), [0xff, 0xfe, 0x00])
        .map_err(|error| error.to_string())?;
    fs::write(
        untimed_path.with_extension("lrc"),
        "[99:99]非法时间\n没有时间标签",
    )
    .map_err(|error| error.to_string())?;
    let sidecar_before = fs::metadata(&sidecar).map_err(|error| error.to_string())?;
    let parked_sidecar = sidecar.with_extension("cached-lrc");
    let mut quit_before: MSG = unsafe { zeroed() };
    let had_quit = unsafe { PeekMessageW(&mut quit_before, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } != 0;
    let hwnd = create_window(Some(&profile), true, false)?;
    let mut lyric_handle = 0;
    let mut active_media_path = None;
    let check = (|| {
        for id in [
            ids::QUEUE,
            ids::REFRESH,
            ids::ADD_FILES,
            ids::REMOVE,
            ids::PLAY,
            ids::PAUSE_RESUME,
            ids::PREVIOUS,
            ids::NEXT,
            ids::STATUS,
            ids::NOW_PLAYING,
            ids::QUEUE_LABEL,
            ids::NOW_PLAYING_LABEL,
            ids::DESKTOP_LYRICS,
        ] {
            if child(hwnd, id) == 0 {
                return Err(format!("隐藏音乐窗口缺少控件 {id:#x}"));
            }
        }
        if with_widget(|widget| widget.queue.needs_poll()).unwrap_or(true) {
            return Err("空闲音乐队列不应启用事件轮询".into());
        }
        let buttons: Vec<_> = [
            ids::QUEUE,
            ids::REFRESH,
            ids::ADD_FILES,
            ids::REMOVE,
            ids::PLAY,
            ids::PAUSE_RESUME,
            ids::PREVIOUS,
            ids::NEXT,
            ids::DESKTOP_LYRICS,
            ids::STOP,
        ]
        .into_iter()
        .map(|id| child(hwnd, id))
        .collect();
        let mut tab = 0;
        for expected in &buttons {
            tab = unsafe { GetNextDlgTabItem(hwnd, tab, 0) };
            if tab != *expected {
                return Err("音乐按钮 Tab 顺序改变或桌面歌词不可键盘到达".into());
            }
        }
        if unsafe { GetNextDlgTabItem(hwnd, tab, 0) } != buttons[0] {
            return Err("音乐窗口 Tab 顺序不能循环".into());
        }
        for expected in buttons.iter().rev().skip(1).chain(buttons.last()) {
            tab = unsafe { GetNextDlgTabItem(hwnd, tab, 1) };
            if tab != *expected {
                return Err("音乐窗口 Shift+Tab 顺序不能循环".into());
            }
        }
        // Empty/idle still opens only on an explicit button command, without
        // starting the playback event timer.
        unsafe { SendMessageW(child(hwnd, ids::DESKTOP_LYRICS), BM_CLICK, 0, 0) };
        lyric_handle = lyrics_handle();
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::CURRENT,
            "请先播放曲目",
        )?;
        if with_widget(|widget| widget.queue.needs_poll()).unwrap_or(true) {
            return Err("空闲时打开歌词启动了音频轮询".into());
        }
        let mut escape: MSG = unsafe { zeroed() };
        escape.hwnd = lyric_handle;
        escape.message = WM_KEYDOWN;
        escape.wParam = windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE as usize;
        if !pre_translate_message(&mut escape) || unsafe { IsWindowVisible(lyric_handle) } != 0 {
            return Err("宿主消息泵未让 Escape 关闭歌词".into());
        }
        with_widget(|widget| {
            widget
                .queue
                .add_files([&media_path, &missing_path, &bad_path, &untimed_path])
        })
        .ok_or("音乐窗口自检状态缺失")?
        .map_err(|error| format!("导入临时静音 WAV 失败：{error}"))?;
        let mut extra_tracks = Vec::new();
        for index in 0..60 {
            let path = media_dir.join(format!("scroll-{index:02}.wav"));
            write_silent_wav(&path).map_err(|error| error.to_string())?;
            extra_tracks.push(path);
        }
        with_widget(|widget| widget.queue.add_files(&extra_tracks))
            .ok_or("音乐窗口自检状态缺失")??;
        with_widget(|widget| widget.queue.select_index(0))
            .ok_or("音乐窗口自检状态缺失")?
            .map_err(|error| format!("选择临时静音 WAV 失败：{error}"))?;
        if !keyboard_action(hwnd, child(hwnd, ids::QUEUE), VK_RETURN as usize) {
            return Err("队列焦点下的 Enter 未触发播放命令".into());
        }
        if !with_widget(|widget| widget.queue.needs_poll() && widget.queue.active_id().is_some())
            .unwrap_or(false)
        {
            return Err("Enter 播放后未进入异步加载状态".into());
        }
        if !keyboard_action_with_ctrl(hwnd, child(hwnd, ids::QUEUE), VK_L as usize, true) {
            return Err("Ctrl+L 未触发桌面歌词开关".into());
        }
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::STATUS,
            "正在加载歌词…",
        )?;
        wait_native("真实静音 WAV 开始播放与首句歌词", || {
            with_widget(|widget| widget.queue.playback_status() == PlaybackStatus::Playing)
                .unwrap_or(false)
                && read_native_text(child(
                    lyric_handle,
                    harbor_music_lyrics_window::control_ids::CURRENT,
                )) == "第一句"
        })?;
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::NEXT,
            "第二句",
        )?;
        let list = child(hwnd, ids::QUEUE);
        unsafe { SendMessageW(list, 0x0197, 24, 0) }; // LB_SETTOPINDEX
        let top = unsafe { SendMessageW(list, 0x018e, 0, 0) }; // LB_GETTOPINDEX
        if top <= 0 {
            return Err("滚动回归没有建立非零列表锚点".into());
        }
        // Temporarily move the fixture after loading. The original bytes and
        // mtime remain available for the final read-only verification.
        fs::rename(&sidecar, &parked_sidecar).map_err(|error| error.to_string())?;
        wait_native("后端 position_ms 驱动下一句", || {
            read_native_text(child(
                lyric_handle,
                harbor_music_lyrics_window::control_ids::CURRENT,
            )) == "第二句"
        })?;
        command(hwnd, ids::PAUSE_RESUME);
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::STATUS,
            "已暂停",
        )?;
        if with_widget(|widget| widget.queue.needs_poll()).unwrap_or(true) {
            return Err("歌词集成使暂停仍持续轮询".into());
        }
        let held = with_widget(|widget| widget.queue.position_ms())
            .flatten()
            .ok_or("暂停位置不可读")?;
        // Use the pre-existing timer ID to verify it was actually disarmed.
        if unsafe { KillTimer(hwnd, TIMER_POLL) } != 0 {
            return Err("暂停后播放计时器仍然存在".into());
        }
        wait_native_delay(std::time::Duration::from_millis(180));
        let after = with_widget(|widget| widget.queue.position_ms())
            .flatten()
            .ok_or("暂停位置消失")?;
        if after.abs_diff(held) > 50 {
            return Err(format!("暂停时媒体时钟仍移动：{held} -> {after}"));
        }
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::CURRENT,
            "第二句",
        )?;
        // Both keyboard keys on the labelled button toggle the same surface.
        for key in [VK_RETURN, VK_SPACE] {
            let mut message: MSG = unsafe { zeroed() };
            message.hwnd = child(hwnd, ids::DESKTOP_LYRICS);
            message.message = WM_KEYDOWN;
            message.wParam = key as usize;
            if !pre_translate_message(&mut message) || unsafe { IsWindowVisible(lyric_handle) } != 0
            {
                return Err(format!("桌面歌词按钮按键 {key} 未关闭浮窗"));
            }
            // Opening while paused must use the cached LRC, not the removed file.
            unsafe { SendMessageW(child(hwnd, ids::DESKTOP_LYRICS), BM_CLICK, 0, 0) };
            expect_lyric_text(
                lyric_handle,
                harbor_music_lyrics_window::control_ids::CURRENT,
                "第二句",
            )?;
            expect_lyric_text(
                lyric_handle,
                harbor_music_lyrics_window::control_ids::STATUS,
                "已暂停",
            )?;
        }
        command(hwnd, ids::PAUSE_RESUME);
        wait_native("继续播放推进歌词", || {
            read_native_text(child(
                lyric_handle,
                harbor_music_lyrics_window::control_ids::CURRENT,
            )) == "第三句"
        })?;
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::STATUS,
            "播放中",
        )?;
        if unsafe { SendMessageW(list, 0x018e, 0, 0) } != top {
            return Err("歌词开关、进度或暂停恢复改变了 .21 列表滚动锚点".into());
        }
        // A user title-bar close stays closed on subsequent playback ticks.
        unsafe { SendMessageW(lyric_handle, WM_CLOSE, 0, 0) };
        wait_native_delay(std::time::Duration::from_millis(260));
        if unsafe { IsWindowVisible(lyric_handle) } != 0
            || with_widget(|widget| widget.queue.playback_status()) != Some(PlaybackStatus::Playing)
        {
            return Err("关闭歌词改变播放或被计时器重新打开".into());
        }
        command(hwnd, ids::DESKTOP_LYRICS);
        expect_lyric_text(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::CURRENT,
            "第三句",
        )?;
        command(hwnd, ids::NEXT);
        if unsafe { IsWindowVisible(lyric_handle) } != 0 {
            return Err("切歌未关闭桌面歌词".into());
        }
        command(hwnd, ids::DESKTOP_LYRICS);
        wait_native("无 LRC 曲目仍可播放", || {
            with_widget(|widget| widget.queue.playback_status()) == Some(PlaybackStatus::Playing)
                && read_native_text(child(
                    lyric_handle,
                    harbor_music_lyrics_window::control_ids::CURRENT,
                )) == "未找到同名 .lrc 歌词"
        })?;
        command(hwnd, ids::NEXT);
        command(hwnd, ids::DESKTOP_LYRICS);
        wait_native("坏 LRC 曲目仍可播放", || {
            with_widget(|widget| widget.queue.playback_status()) == Some(PlaybackStatus::Playing)
                && read_native_text(child(
                    lyric_handle,
                    harbor_music_lyrics_window::control_ids::CURRENT,
                )) == "歌词加载失败"
        })?;
        if !read_native_text(child(
            lyric_handle,
            harbor_music_lyrics_window::control_ids::NEXT,
        ))
        .contains("编码无效")
        {
            return Err("坏 LRC 未显示具体解码错误".into());
        }
        command(hwnd, ids::NEXT);
        command(hwnd, ids::DESKTOP_LYRICS);
        wait_native("无有效定时句的 LRC", || {
            read_native_text(child(
                lyric_handle,
                harbor_music_lyrics_window::control_ids::CURRENT,
            )) == "歌词文件没有有效的时间标签"
        })?;
        // Explicit replay of the same ID also has a new source generation.
        command(hwnd, ids::PLAY);
        if unsafe { IsWindowVisible(lyric_handle) } != 0 {
            return Err("同曲目重播未关闭上一次播放的歌词".into());
        }
        // The short fifth WAV must naturally advance through the real backend;
        // an automatic source change dismisses lyrics in that same timer tick.
        with_widget(|widget| widget.queue.select_index(4)).ok_or("音乐窗口自检状态缺失")??;
        command(hwnd, ids::PLAY);
        let short_id = with_widget(|widget| widget.queue.active_id().map(str::to_owned))
            .flatten()
            .ok_or("自然结束自检缺少当前曲目")?;
        command(hwnd, ids::DESKTOP_LYRICS);
        wait_native("自然播放结束关闭歌词并切换下一曲", || {
            (unsafe { IsWindowVisible(lyric_handle) } == 0)
                && with_widget(|widget| {
                    widget.queue.active_id().is_some()
                        && widget.queue.active_id() != Some(short_id.as_str())
                })
                .unwrap_or(false)
        })?;
        command(hwnd, ids::DESKTOP_LYRICS);
        fs::rename(&parked_sidecar, &sidecar).map_err(|error| error.to_string())?;
        let config = profile.join(harbor_music_library::CONFIG_FILE);
        let config_before = fs::read(&config).map_err(|error| error.to_string())?;
        let modified = fs::metadata(&config)
            .and_then(|meta| meta.modified())
            .map_err(|error| error.to_string())?;
        command(hwnd, ids::DESKTOP_LYRICS);
        command(hwnd, ids::DESKTOP_LYRICS);
        if fs::read(&config).map_err(|error| error.to_string())? != config_before
            || fs::metadata(&config)
                .and_then(|meta| meta.modified())
                .map_err(|error| error.to_string())?
                != modified
        {
            return Err("歌词开关重写了队列配置".into());
        }
        let sidecar_after = fs::metadata(&sidecar).map_err(|error| error.to_string())?;
        if fs::read(&sidecar).map_err(|error| error.to_string())? != lrc.as_bytes()
            || sidecar_after.len() != sidecar_before.len()
            || sidecar_after
                .modified()
                .map_err(|error| error.to_string())?
                != sidecar_before
                    .modified()
                    .map_err(|error| error.to_string())?
        {
            return Err("歌词读取改变了 LRC 字节".into());
        }
        active_media_path = with_widget(|widget| {
            widget.queue.active_id().and_then(|id| {
                widget
                    .queue
                    .tracks()
                    .iter()
                    .find(|track| track.id() == id)
                    .map(|track| track.path().to_owned())
            })
        })
        .flatten();
        println!("music-panel .23 native: backend position_ms, LRC cache, pause/resume, keyboard, missing/bad LRC, 64-row scroll anchor, source change, read-only files and close PASS");
        Ok(())
    })();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
    check?;
    if unsafe { IsWindow(hwnd) } != 0
        || MAIN_HWND.with(Cell::get) != 0
        || unsafe { IsWindow(lyric_handle) } != 0
        || LYRICS.with(|slot| slot.borrow().is_some())
    {
        return Err("关闭隐藏的音乐面板未释放原生窗口".into());
    }
    let mut quit: MSG = unsafe { zeroed() };
    if !had_quit && unsafe { PeekMessageW(&mut quit, 0, WM_QUIT, WM_QUIT, PM_NOREMOVE) } != 0 {
        return Err("隐藏歌词集成自检产生了 WM_QUIT".into());
    }
    let released_path = media_path.with_file_name("keyboard-play-released.wav");
    fs::rename(&media_path, &released_path)
        .map_err(|error| format!("关闭后临时 WAV 仍被占用：{error}"))?;
    fs::remove_file(&released_path)
        .map_err(|error| format!("清理已释放的临时 WAV 失败：{error}"))?;
    let active_media_path = active_media_path.ok_or("关闭时没有可验证的活跃媒体")?;
    let released_active = active_media_path.with_extension("released-wav");
    fs::rename(&active_media_path, &released_active)
        .map_err(|error| format!("关闭音乐后活跃 WAV 仍被占用：{error}"))?;
    harbor_music_playback::self_check()?;
    Ok(())
}

fn lyrics_handle() -> HWND {
    LYRICS.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(0, |surface| surface.window.native_handle())
    })
}

fn read_native_text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let read =
        unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..read])
}

fn expect_lyric_text(hwnd: HWND, id: u32, expected: &str) -> Result<(), String> {
    let actual = read_native_text(child(hwnd, id));
    if actual == expected {
        Ok(())
    } else {
        Err(format!("歌词控件 {id}：预期 {expected:?}，实际 {actual:?}"))
    }
}

fn pump_native() {
    unsafe {
        let mut message: MSG = zeroed();
        while PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) != 0 {
            if message.message == WM_QUIT {
                PostQuitMessage(message.wParam as i32);
                break;
            }
            if !pre_translate_message(&mut message) {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn wait_native(description: &str, ready: impl Fn() -> bool) -> Result<(), String> {
    let start = std::time::Instant::now();
    loop {
        pump_native();
        if ready() {
            return Ok(());
        }
        if start.elapsed() >= std::time::Duration::from_secs(10) {
            return Err(format!(
                "音乐歌词自检超时：{description}；{}",
                with_widget(|widget| widget.queue.status_text().to_owned()).unwrap_or_default()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn wait_native_delay(duration: std::time::Duration) {
    let start = std::time::Instant::now();
    while start.elapsed() < duration {
        pump_native();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

struct SelfCheckDir(PathBuf);

impl SelfCheckDir {
    fn new() -> Result<Self, String> {
        for attempt in 0..100 {
            let path = std::env::temp_dir().join(format!(
                "harbor-music-panel-native-check-{}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("创建临时音乐面板目录失败：{error}")),
            }
        }
        Err("无法创建唯一的临时音乐面板目录".into())
    }
}

impl Drop for SelfCheckDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_select_dialog_buffer_parses_single_and_multiple_files() {
        let single = [
            "C:\\音频\\一.wav\0\0".encode_utf16().collect::<Vec<_>>(),
            vec![0; 4],
        ]
        .concat();
        assert_eq!(
            parse_file_dialog_buffer(&single),
            [PathBuf::from("C:\\音频\\一.wav")]
        );
        let multi: Vec<u16> = "C:\\音频\0一.wav\0二.wav\0\0".encode_utf16().collect();
        assert_eq!(
            parse_file_dialog_buffer(&multi),
            [
                PathBuf::from("C:\\音频\\一.wav"),
                PathBuf::from("C:\\音频\\二.wav")
            ]
        );
    }

    #[test]
    fn hidden_music_window_dpi_change_and_prefs_replace_hfont_cleanly() {
        use windows_sys::Win32::Graphics::Gdi::{GetObjectW, LOGFONTW};

        let dir = SelfCheckDir::new().expect("create temp music dir");
        let hwnd = create_window(Some(&dir.0), true, false).expect("create hidden music window");
        assert!(current_dpi(hwnd) >= 72);

        let play_btn = child(hwnd, ids::PLAY);
        assert_ne!(play_btn, 0);
        let font_before = unsafe { SendMessageW(play_btn, WM_GETFONT, 0, 0) } as HFONT;
        assert_ne!(font_before, 0);
        let mut lf: LOGFONTW = unsafe { zeroed() };
        assert!(
            unsafe {
                GetObjectW(
                    font_before,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } > 0,
            "initial music control HFONT must be live"
        );

        let suggested = RECT {
            left: 20,
            top: 20,
            right: 20 + 1170,
            bottom: 20 + 840,
        };
        let dpi_144: usize = (144usize << 16) | 144usize;
        unsafe {
            SendMessageW(
                hwnd,
                WM_DPICHANGED_MSG,
                dpi_144,
                (&suggested as *const RECT) as isize,
            );
        }
        assert_eq!(with_widget(|w| w.dpi), Some(144));

        let font_after_dpi = unsafe { SendMessageW(play_btn, WM_GETFONT, 0, 0) } as HFONT;
        assert_ne!(font_after_dpi, 0);
        assert_ne!(font_after_dpi, font_before);
        assert!(
            unsafe {
                GetObjectW(
                    font_after_dpi,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } > 0,
            "post-DPI music HFONT must be live"
        );
        assert_eq!(
            unsafe {
                GetObjectW(
                    font_before,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "previous music HFONT must be deleted after WM_SETFONT"
        );

        let prefs_msg = preferences_changed_message();
        if prefs_msg != 0 {
            unsafe { SendMessageW(hwnd, prefs_msg, 0, 0) };
        }
        let font_after_prefs = unsafe { SendMessageW(play_btn, WM_GETFONT, 0, 0) } as HFONT;
        assert_ne!(font_after_prefs, 0);
        assert!(
            unsafe {
                GetObjectW(
                    font_after_prefs,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            } > 0,
            "post-preferences music HFONT must be live"
        );

        unsafe { SendMessageW(hwnd, WM_CLOSE, 0, 0) };
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
        assert_eq!(
            unsafe {
                GetObjectW(
                    font_after_prefs,
                    size_of::<LOGFONTW>() as i32,
                    (&mut lf as *mut LOGFONTW).cast(),
                )
            },
            0,
            "final music HFONT must be freed after window close"
        );
    }
}

pub(super) fn run_media47(
    profile: &Path,
    config: &Path,
    visible: bool,
    report: Option<&Path>,
) -> Result<(), String> {
    online::configure(config, profile, report)?;
    let app_id = wide("HarborDesk.Media47");
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr());
    }
    let hwnd = create_window(Some(profile), false, visible)?;
    online::record(hwnd, "ready");
    let result = message_loop();
    if unsafe { IsWindow(hwnd) } != 0 {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    online::record(hwnd, "message-loop-exit");
    result
}

pub(super) fn configure_visual(config:Option<&Path>,profile:&Path)->Result<(),String>{online::configure_visual(config,profile)}
