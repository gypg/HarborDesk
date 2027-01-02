pub(super) mod card;
#[cfg(feature = "content-qa")]
mod owned_feed;
mod extras;
pub(super) mod layout_wire;
pub(super) mod pins;
pub(super) mod progress;
pub(crate) mod readings;
use super::*;
use crate::scene::smooth::{Status, StatusKind, Zone};
use harbor_activity_island::{
    activities::{Activity, Command, Focus, Frame, Session, Source},
    LocalMediaObserver, MediaSelection, MediaWheel, MusicAction, SystemMediaInfo, SystemMediaObserver,
};
use harbor_app_preferences::{smooth_layout::Module, Language};
use modern_menu::{Entry, Icon};
use std::time::Duration;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub(super) const STYLE: u32 = 8198;
pub(super) const ACTIVITY: u32 = 8199;
pub(super) const CONTROLS: u32 = 8200;
pub(super) const TRAY: u32 = 8201;
pub(super) const EXTRA_BUTTONS: std::ops::RangeInclusive<u32> = extras::APPS..=extras::MORE;
const FOCUS: u32 = 201;
const PREVIOUS: u32 = 202;
const PLAY: u32 = 203;
const NEXT: u32 = 204;

pub(super) fn button(zone: Zone) -> u32 {
    match zone {
        Zone::Edit => 217,
        Zone::Launcher => 180,
        Zone::Search => harbor_studio::bridge::OPEN_SPOTLIGHT as u32,
        Zone::Overview => harbor_studio::bridge::OPEN_WINDOW_OVERVIEW as u32,
        Zone::Tray | Zone::Favorite(_) | Zone::Overflow(_) => TRAY,
        Zone::Activity => ACTIVITY,
        Zone::Controls => CONTROLS,
        _ => extras::button(zone),
    }
}

pub(super) fn target(zone: Zone, revision: u64) -> input::Target {
    match zone {
        Zone::Favorite(index) => input::Target::Favorite(Some(index), revision),
        Zone::Overflow(_) => input::Target::Favorite(None, revision),
        _ => input::Target::Button(button(zone)),
    }
}

pub(super) struct Feed {
    session: Option<Session>,
    frame: Frame,
    local: Option<LocalMediaObserver>,
    system: Option<SystemMediaObserver>,
    selection: Option<MediaSelection>,
    track: Option<SystemMediaInfo>,
    wheel: MediaWheel,
    feedback: Option<(u64, Instant, String)>,
    #[cfg(feature = "content-qa")]
    owned: owned_feed::State,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            session: (!cfg!(feature = "content-qa")).then(Session::default),
            frame: Frame::default(),
            local: (!cfg!(feature = "content-qa")).then(LocalMediaObserver::start).flatten(),
            system: (!cfg!(feature = "content-qa")).then(SystemMediaObserver::start).flatten(),
            selection: None,
            track: None,
            wheel: MediaWheel::default(),
            feedback: None,
            #[cfg(feature = "content-qa")]
            owned: owned_feed::State::default(),
        }
    }
}

impl Feed {
    fn media_changed(&self) -> bool {
        self.local.as_ref().is_some_and(LocalMediaObserver::has_update)
            || self.system.as_ref().and_then(SystemMediaObserver::selection) != self.selection
    }

    fn refresh_media(&mut self) {
        let local = self.local.as_mut().and_then(LocalMediaObserver::poll);
        let (selection, external) = self.system.as_ref().and_then(SystemMediaObserver::selected).unzip();
        self.selection = selection;
        let next = if harbor_activity_island::prefer_local(
            local.as_ref().map(|track| track.playing),
            external.as_ref().map(|track| track.playing),
            selection.is_some_and(|current| current.pinned),
        ) { local } else { external };
        if self.track.as_ref().map(|track| track.target) != next.as_ref().map(|track| track.target) {
            self.feedback = None;
            self.wheel = MediaWheel::default();
        }
        self.track = next;
    }

    fn control(&self, target: u64, action: MusicAction) -> bool {
        self.local.as_ref().is_some_and(|local| local.control(target, action))
            || self.system.as_ref().is_some_and(|system| system.control(target, action))
    }

    fn media_text(&self, track: &SystemMediaInfo) -> String {
        if let Some((target, until, label)) = &self.feedback {
            if *target == track.target && *until > Instant::now() { return label.clone(); }
        }
        self.system.as_ref().and_then(|system| system.lyric(track.target))
            .filter(|line| !line.trim().is_empty())
            .map(|line| if track.estimated { format!("≈ {line}") } else { line })
            .unwrap_or_else(|| track.title.clone())
    }

    fn refresh_text(&mut self, status: &mut Status) -> bool {
        let Some(track) = self.track.as_ref().filter(|track| track.playing) else { return false };
        if let Some((target, until, _)) = &self.feedback {
            if *target == track.target && *until > Instant::now() { return false; }
            self.feedback = None;
        } else if self.system.is_none() || track.position_secs.is_none() || track.artist.is_empty() {
            return false;
        }
        let text = self.media_text(track);
        if status.text == text { return false; }
        status.text = text;
        true
    }
}

fn clock() -> Status {
    let mut time: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut time) };
    Status {
        text: format!("{} / {}", time.wMonth, time.wDay),
        short: format!("{:02}:{:02}", time.wHour, time.wMinute),
        ..Status::default()
    }
}

fn message(frame: &Frame, track: Option<&SystemMediaInfo>, attention: Option<&str>, language: Language) -> Status {
    let percent = |ratio: f32| (ratio.clamp(0., 1.) * 100.).floor() as u8;
    let active = |kind: StatusKind, text: String, short: String, progress: Option<u8>| Status {
        kind,
        text,
        short,
        progress,
        active: true,
        beat: 0,
    };
    if frame.focus_alert_pending() {
        return active(StatusKind::Alert, Focus::complete_label(language).into(), "✓".into(), Some(100));
    }
    let playing = track.filter(|media| media.playing);
    match frame.primary(playing.map(|media| media.playing)) {
        Some(item @ Activity::Download(id)) => {
            let Some(job) = frame.downloads.iter().find(|job| job.id == id) else { return clock() };
            let text = frame.label(item, language).unwrap_or_default();
            active(StatusKind::Download, text, job.amount(), job.percent())
        }
        Some(item @ Activity::Focus) => {
            let text = frame.label(item, language).unwrap_or_default();
            let short = text.split_whitespace().last().unwrap_or("").to_owned();
            active(StatusKind::Focus, text, short, frame.progress(item).map(percent))
        }
        _ if attention.is_some() => active(
            StatusKind::Alert,
            format!("• {}", attention.unwrap_or_default()),
            tr(language, "提醒", "提醒", "Alert").into(),
            None,
        ),
        _ => match playing {
            Some(media) => {
                let progress = media.position_secs.zip(media.duration_secs)
                    .filter(|(_, duration)| *duration > 0)
                    .map(|(position, duration)| position as f32 / duration as f32);
                active(StatusKind::Media, media.title.clone(), "♫".into(), progress.map(percent))
            }
            None => clock(),
        },
    }
}

fn attention(scene: &Scene) -> Option<&str> {
    scene.order.iter().copied().find(|slot| scene.needs_attention(*slot)).map(|slot| scene.name(slot))
}

#[cfg(feature = "content-qa")]
pub(super) unsafe fn owned_event(dock: HWND, operation: WPARAM, value: LPARAM) -> LRESULT {
    unsafe { owned_feed::dispatch(dock, operation, value) }
}

#[cfg(feature = "content-qa")]
pub(super) unsafe fn owned_layout(dock: HWND, operation: WPARAM, value: LPARAM) -> LRESULT {
    unsafe { owned_feed::layout(dock, operation, value) }
}

#[cfg(feature = "content-qa")]
pub(super) fn owned_query(ui: &Ui, selector: usize) -> isize {
    owned_feed::query(ui, selector)
}

pub(super) fn poll(ui: &mut Ui) -> bool {
    let readings_changed = readings::poll(ui);
    if !ui.scene.shows_module(Module::Activity) {
        ui.smooth_feed = None;
        return readings_changed;
    }
    if ui.action_log.is_some() || ui.polling != polling::Mode::Idle {
        return readings_changed;
    }
    let reset_card = ui.policy.pause_background_effects
        && (ui.scene.capsule.open() || ui.scene.capsule.phase() > 0.);
    if ui.policy.pause_background_effects {
        ui.smooth_feed = None;
        ui.scene.capsule = Default::default();
    } else {
        let feed = ui.smooth_feed.get_or_insert_with(Feed::default);
        if let Some(session) = feed.session.as_mut() {
            feed.frame = session.poll(false).0;
            feed.refresh_media();
        }
    }
    sync_status(ui) || reset_card || readings_changed
}

fn sync_status(ui: &mut Ui) -> bool {
    let next = if let Some(feed) = &ui.smooth_feed {
        let mut next = message(&feed.frame, feed.track.as_ref(), attention(&ui.scene), ui.prefs.language);
        if let Some(track) = feed.track.as_ref().filter(|_| next.kind == StatusKind::Media) {
            next.text = feed.media_text(track);
            next.beat = ui.scene.smooth.as_ref().map_or(0, |status| status.beat);
        }
        next
    } else { clock() };
    let changed = ui.scene.smooth.as_ref() != Some(&next);
    ui.scene.smooth = Some(next);
    card::update(ui) || changed
}

fn available(ui: &Ui) -> bool {
    ui.action_log.is_none() && ui.polling == polling::Mode::Idle && !ui.display.suspended
        && !ui.policy.pause_background_effects && !ui.edge.as_ref().is_some_and(edge_host::State::hidden)
        && ui.scene.smooth.is_some() && ui.scene.edit.is_none() && ui.drop_hint.is_none()
}

fn interactive(ui: &Ui) -> bool {
    available(ui) && ui.scene.shows_module(Module::Activity)
        && ui.scene.smooth.as_ref().is_some_and(|status| status.kind == StatusKind::Media)
}

pub(super) fn tick(ui: &mut Ui) -> bool {
    if !available(ui) || !ui.scene.shows_module(Module::Activity) { return false; }
    let media_changed = if let Some(feed) = ui.smooth_feed.as_mut().filter(|feed| feed.media_changed()) {
        feed.refresh_media();
        sync_status(ui)
    } else { false };
    let animate = !ui.reduced && !ui.scene.capsule.open();
    let Some(status) = ui.scene.smooth.as_mut().filter(|status| status.kind == StatusKind::Media) else {
        return media_changed;
    };
    if animate { status.beat = (status.beat + 1) % 12; }
    let changed = !media_changed && ui.smooth_feed.as_mut().is_some_and(|feed| feed.refresh_text(status));
    if changed { card::update(ui); }
    animate || media_changed || changed
}

#[derive(Debug, PartialEq, Eq)]
enum WheelCommand {
    Volume(i32),
    Skip(MusicAction),
    Unavailable,
}

fn wheel_command(track: &SystemMediaInfo, shift: bool, steps: i32) -> Option<WheelCommand> {
    if !track.playing || steps == 0 { return None; }
    if !shift { return Some(WheelCommand::Volume(steps)); }
    let action = if steps > 0 { MusicAction::Previous } else { MusicAction::Next };
    Some(if track.actions.contains(&Some(action)) { WheelCommand::Skip(action) } else { WheelCommand::Unavailable })
}

pub(super) unsafe fn wheel(dock: HWND, keys: WPARAM, point: LPARAM) -> bool {
    let shift = match keys as u16 { 0 => false, 4 => true, _ => return false };
    let delta = (keys >> 16) as i16;
    if delta == 0 || sizing::active() || GetCapture() != 0 { return false; }
    let mut cursor = POINT { x: point as i16 as i32, y: (point >> 16) as i16 as i32 };
    if ScreenToClient(dock, &mut cursor) == 0
        || !matches!(input::target(dock, cursor.x, cursor.y), Some(input::Target::Button(ACTIVITY) | input::Target::Card(_)))
    {
        return false;
    }
    let handled = with(|ui| {
        if !interactive(ui) || ui.drop_hint.is_some() { return false; }
        let Some(feed) = &mut ui.smooth_feed else { return false };
        let Some(track) = feed.track.as_ref().filter(|track| track.playing) else { return false };
        let target = track.target;
        let steps = feed.wheel.steps(target, shift, delta);
        let language = ui.prefs.language;
        let label = match wheel_command(track, shift, steps) {
            None => return true,
            Some(WheelCommand::Volume(steps)) => {
                let outcome = feed.local.as_ref().and_then(|local| local.adjust_volume(target, steps))
                    .or_else(|| feed.system.as_ref()?.adjust_volume(target, steps));
                match outcome {
                    Some(volume) => format!("{}% · {}", volume.percent, volume.target_label),
                    None => tr(language, "音量不可用", "音量不可用", "No volume").into(),
                }
            }
            Some(WheelCommand::Skip(action)) if feed.control(target, action) => {
                if action == MusicAction::Next {
                    tr(language, "下一首", "下一首", "Next").into()
                } else {
                    tr(language, "上一首", "上一首", "Previous").into()
                }
            }
            _ => tr(language, "当前不可切歌", "目前無法切歌", "Skip unavailable").into(),
        };
        feed.feedback = Some((target, Instant::now() + Duration::from_millis(900), label.clone()));
        if let Some(status) = ui.scene.smooth.as_mut() { status.text = label; }
        card::update(ui);
        true
    }) == Some(true);
    if handled { InvalidateRect(dock, null(), 0); }
    handled
}

fn download_destination(source: Source) -> u32 {
    match source {
        Source::Wallpaper => 163,
        Source::Update => 165,
    }
}

fn entries(ui: &mut Ui) -> (Vec<Entry>, Option<u64>) {
    let language = ui.prefs.language;
    let now = clock();
    let mut items = vec![Entry::Header(format!("{}    {}", now.short, now.text))];
    if let Some(name) = attention(&ui.scene) {
        items.push(Entry::action(button(Zone::Overview), format!("• {name}"), Icon::Layers));
    }
    let mut target = None;
    if let Some(feed) = &ui.smooth_feed {
        for job in feed.frame.downloads.iter().take(3) {
            items.push(Entry::action(download_destination(job.source), job.label(language), Icon::Open));
        }
        let focus = feed.frame.focus;
        let title = if focus.running() {
            tr(language, "暂停", "暫停", "Pause")
        } else {
            tr(language, "开始", "開始", "Start")
        };
        items.push(Entry::action(FOCUS, format!("{title} · {}", focus.label(language)), Icon::Spark));
        if let Some(track) = &feed.track {
            target = Some(track.target);
            let label = if track.playing {
                tr(language, "暂停", "暫停", "Pause")
            } else {
                tr(language, "播放", "播放", "Play")
            };
            let toggle = if track.playing { MusicAction::Pause } else { MusicAction::Resume };
            if track.actions.contains(&Some(toggle)) {
                items.push(Entry::action(PLAY, format!("{label} · {}", track.title), Icon::Open));
            } else {
                items.push(Entry::Header(track.title.clone()));
            }
            if track.actions.contains(&Some(MusicAction::Previous)) {
                items.push(Entry::action(PREVIOUS, tr(language, "上一首", "上一首", "Previous"), Icon::Edge));
            }
            if track.actions.contains(&Some(MusicAction::Next)) {
                items.push(Entry::action(NEXT, tr(language, "下一首", "下一首", "Next"), Icon::Edge));
            }
        }
    }
    items.extend([
        Entry::Separator,
        Entry::action(TRAY, tr(language, "后台运行程序", "後台執行程式", "Background apps"), Icon::Open),
        Entry::action(154, tr(language, "日历", "日曆", "Calendar"), Icon::Layers),
        Entry::action(158, tr(language, "今日待办", "今日待辦", "Today"), Icon::Pin),
        Entry::action(153, tr(language, "时钟与倒计时", "時鐘與倒計時", "Clock & timer"), Icon::Open),
        Entry::action(162, tr(language, "本地音乐", "本機音樂", "Music"), Icon::Folder),
        Entry::action(169, tr(language, "主控台", "主控台", "Studio"), Icon::Settings),
    ]);
    (items, target)
}

#[cfg(feature = "content-qa")]
pub(super) unsafe fn toggle_card(dock: HWND) {
    card::toggle(dock);
}

pub(super) unsafe fn open(dock: HWND, id: u32) {
    if id == ACTIVITY && card::toggle(dock) {
        return;
    }
    popup(dock, id);
}

pub(super) unsafe fn popup(dock: HWND, id: u32) {
    let Some(area) = with(|ui| {
        if ui.action_log.is_some() { return None; }
        ui.scene.smooth_areas()?.all()
            .find(|(zone, _)| button(*zone) == id).map(|(_, area)| area)
    }).flatten() else { return };
    let Some(rect) = input::screen_rect(dock, area) else { return };
    popup_at(dock, id, rect);
}

unsafe fn popup_at(dock: HWND, id: u32, rect: RECT) {
    if EXTRA_BUTTONS.contains(&id) {
        extras::open(dock, id, rect);
        return;
    }
    if id == TRAY {
        let anchor = harbor_control_center::Bounds {
            left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom,
        };
        let _ = crate::actions::open_tray_popup_in_process(Some(anchor));
        return;
    }
    if id == CONTROLS {
        let anchor = harbor_control_center::Bounds {
            left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom,
        };
        if let Err(error) = crate::actions::execute(dock, crate::actions::Action::Center, Some(anchor), None) {
            with(|ui| ui.notice = Some(error));
        }
        return;
    }
    let Some((items, target)) = with(entries) else { return };
    let point = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
    let selected = modern_menu::show(dock, point, items);
    if selected == 0 || with(|ui| ui.scene.smooth.is_some()) != Some(true) {
        return;
    }
    if !matches!(selected, FOCUS | PLAY | PREVIOUS | NEXT) {
        command(dock, selected);
        return;
    }
    with(|ui| {
        let Some(feed) = &mut ui.smooth_feed else { return };
        if selected == FOCUS {
            if let Some(session) = feed.session.as_mut() {
                session.command(Command::Toggle);
            }
        } else if let Some(track) = feed.track.as_ref().filter(|track| Some(track.target) == target) {
            let action = match selected {
                PREVIOUS => MusicAction::Previous,
                NEXT => MusicAction::Next,
                _ if track.playing => MusicAction::Pause,
                _ => MusicAction::Resume,
            };
            if track.actions.contains(&Some(action)) {
                feed.control(track.target, action);
            }
        }
        poll(ui);
    });
    refresh(dock);
}

#[cfg(test)]
pub(super) unsafe fn check_capsule(dock: HWND) -> Result<(), String> {
    use harbor_activity_island::{MusicPublisher, MusicRegistration, MusicSnapshot, MusicState, Profile, MUSIC_ACTION};
    assert_eq!(GetShellWindow(), 0);
    assert_eq!(with(|ui| ui.scene.strip.size.scale), Some(50));
    let profile = Profile::default_profile()?;
    let mut publisher = MusicPublisher::new(&profile).unwrap();
    let registration = MusicRegistration::new(&profile, &publisher.binding()).unwrap();
    registration.attach_window(dock).unwrap();
    let song = MusicSnapshot {
        generation: 1,
        state: MusicState::Playing,
        title: Some("静音验收".into()),
        position_ms: Some(4000),
        duration_ms: Some(120000),
        ..MusicSnapshot::idle()
    };
    publisher.publish(song.clone()).unwrap();
    let (buttons, log) = with(|ui| {
        let log = ui.action_log.take().unwrap();
        ui.reduced = false;
        ui.policy.pause_background_effects = false;
        ui.smooth_feed = Some(Feed {
            session: Some(Session::open(&profile)),
            frame: Frame::default(),
            local: Some(LocalMediaObserver::start().unwrap()),
            system: None,
            selection: None,
            track: None,
            wheel: MediaWheel::default(),
            feedback: None,
            #[cfg(feature = "content-qa")]
            owned: owned_feed::State::default(),
        });
        assert!(poll(ui));
        let status = ui.scene.smooth.as_ref().unwrap();
        assert_eq!(status.kind, StatusKind::Media);
        assert_eq!(status.text, "静音验收");
        assert_eq!(status.progress, Some(3));
        (ui.scene.smooth_areas().unwrap().buttons, log)
    }).unwrap();
    let area = |zone| buttons.iter().find(|entry| entry.0 == zone).unwrap().1;
    let mut frames = std::collections::HashSet::new();
    let viewport = view(dock);
    let capsule = area(Zone::Activity);
    let bounds = viewport.rect(capsule.x, capsule.y, capsule.x + capsule.width, capsule.y + capsule.height);
    for phase in 1..=12 {
        SendMessageW(dock, WM_TIMER, EDGE_SUMMON_TIMER, 0);
        assert_eq!(with(|ui| ui.scene.smooth.as_ref().unwrap().beat), Some(phase % 12));
        UpdateWindow(dock);
        let pixels = with(|ui| ui.live.as_ref().unwrap().capture()).unwrap()?;
        let mut patch = Vec::new();
        for row in bounds.top..bounds.bottom {
            let offset = row * viewport.w;
            patch.extend_from_slice(&pixels[(offset + bounds.left) as usize..(offset + bounds.right) as usize]);
        }
        frames.insert(patch);
    }
    assert_eq!(frames.len(), 12);
    let scroll = |zone, delta: i16| {
        let rect = input::screen_rect(dock, area(zone)).unwrap();
        let point = ((rect.left + rect.right) / 2) as u16 as LPARAM
            | (((rect.top + rect.bottom) / 2) as u16 as LPARAM) << 16;
        SendMessageW(dock, WM_MOUSEWHEEL, ((delta as u16 as WPARAM) << 16) | 4, point);
        let mut message = zeroed();
        (PeekMessageW(&mut message, dock, MUSIC_ACTION, MUSIC_ACTION, PM_REMOVE) != 0)
            .then(|| publisher.action(message.wParam, message.lParam).unwrap())
    };
    assert_eq!(scroll(Zone::Controls, -120), None);
    assert_eq!(scroll(Zone::Activity, -60), None);
    assert_eq!(scroll(Zone::Activity, -60), Some(MusicAction::Next));
    assert_eq!(scroll(Zone::Activity, 120), Some(MusicAction::Previous));
    with(|ui| {
        let feed = ui.smooth_feed.as_mut().unwrap();
        let (_, until, label) = feed.feedback.as_mut().unwrap();
        assert_eq!(ui.scene.smooth.as_ref().unwrap().text, *label);
        *until = Instant::now() - Duration::from_millis(1);
        ui.reduced = true;
        let phase = ui.scene.smooth.as_ref().unwrap().beat;
        assert!(tick(ui), "expired feedback should not wait for another player poll");
        assert_eq!(ui.scene.smooth.as_ref().unwrap().text, "静音验收");
        assert_eq!(ui.scene.smooth.as_ref().unwrap().beat, phase);
        assert!(!tick(ui));
        ui.reduced = false;
        ui.display.suspended = true;
        assert!(!tick(ui));
        ui.display.suspended = false;
        ui.polling = polling::Mode::Covered;
        assert!(!tick(ui));
        ui.polling = polling::Mode::Idle;
    });
    card::tests::check(dock, bounds, &mut publisher, song)?;
    with(|ui| {
        ui.action_log = Some(log);
        ui.smooth_feed = None;
        ui.reduced = true;
    });
    polling::coverage(dock, false);
    println!("Smooth 50%: 12 distinct capsule frames, Shift+wheel -60/-60 and +120 delivered Next and Previous");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_wheel_never_turns_an_unsupported_skip_into_volume() {
        let mut track = SystemMediaInfo { playing: true, ..Default::default() };
        assert_eq!(wheel_command(&track, false, -1), Some(WheelCommand::Volume(-1)));
        assert_eq!(wheel_command(&track, true, -1), Some(WheelCommand::Unavailable));
        track.actions[2] = Some(MusicAction::Next);
        assert_eq!(wheel_command(&track, true, -1), Some(WheelCommand::Skip(MusicAction::Next)));
        assert_eq!(wheel_command(&track, true, 1), Some(WheelCommand::Unavailable));
        assert_eq!(wheel_command(&track, false, 0), None);
        track.playing = false;
        assert_eq!(wheel_command(&track, false, 1), None);
    }

    #[test]
    fn compact_download_keeps_received_amount_and_unit_without_content_length() {
        let mut frame = Frame::default();
        frame.downloads.push(serde_json::from_str(
            r#"{"id":1,"source":"Update","bytes":13107200,"total":0,"pid":0,"created":1}"#,
        ).unwrap());
        for (bytes, expected) in [(13107200, "12.5 MB"), (0, "0 B"), (900, "900 B"), (1536, "1.5 KB"), (1 << 31, "2.0 GB")] {
            frame.downloads[0].bytes = bytes;
            let status = message(&frame, None, None, Language::SimplifiedChinese);
            assert_eq!(status.progress, None);
            assert_eq!(status.short, expected);
            assert_eq!(status.text, format!("↓ 更新 {expected}"));
        }
    }

    #[test]
    fn large_download_does_not_reach_one_hundred_percent_before_the_last_byte() {
        let mut frame = Frame::default();
        frame.downloads.push(serde_json::from_str(
            r#"{"id":1,"source":"Wallpaper","bytes":1073741823,"total":1073741824,"pid":0,"created":1}"#,
        ).unwrap());
        let status = message(&frame, None, None, Language::SimplifiedChinese);
        assert_eq!(status.short, "99%");
        assert_eq!(status.progress, Some(99));
        frame.downloads[0].bytes += 1;
        let complete = message(&frame, None, None, Language::SimplifiedChinese);
        assert_eq!(complete.short, "100%");
        assert_eq!(complete.progress, Some(100));
    }

    #[test]
    fn activity_prefers_a_download_over_music_and_does_not_keep_a_paused_song() {
        let mut frame = Frame::default();
        let language = Language::SimplifiedChinese;
        let media = SystemMediaInfo { playing: true, title: "Harbor".into(), ..Default::default() };
        let music = message(&frame, Some(&media), None, language);
        assert_eq!(music.kind, StatusKind::Media);
        assert_eq!(music.text, "Harbor");
        let alert = message(&frame, Some(&media), Some("应用"), language);
        assert_eq!(alert.kind, StatusKind::Alert);
        assert_eq!(alert.text, "• 应用");
        frame.downloads.push(serde_json::from_str(r#"{"id":1,"source":"Wallpaper","bytes":1,"total":4,"pid":0,"created":1}"#).unwrap());
        let status = message(&frame, Some(&media), None, language);
        assert_eq!(status.kind, StatusKind::Download);
        assert_eq!(status.text, "↓ 壁纸 25%");
        assert_eq!(status.progress, Some(25));
        frame.downloads.clear();
        let paused = SystemMediaInfo { playing: false, ..media };
        let idle = message(&frame, Some(&paused), None, language);
        assert!(!idle.active);
        assert_eq!(idle.kind, StatusKind::Idle);
    }
}
