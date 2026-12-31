use super::*;
use crate::scene::smooth::{Status, StatusKind, Zone};
use harbor_activity_island::{
    activities::{Activity, Command, Focus, Frame, Session, Source},
    LocalMediaObserver, MusicAction, SystemMediaInfo, SystemMediaObserver,
};
use harbor_app_preferences::Language;
use modern_menu::{Entry, Icon};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub(super) const STYLE: u32 = 8198;
pub(super) const ACTIVITY: u32 = 8199;
pub(super) const CONTROLS: u32 = 8200;
pub(super) const TRAY: u32 = 8201;
const FOCUS: u32 = 201;
const PREVIOUS: u32 = 202;
const PLAY: u32 = 203;
const NEXT: u32 = 204;

pub(super) fn button(zone: Zone) -> u32 {
    match zone {
        Zone::Launcher => 180,
        Zone::Search => harbor_studio::bridge::OPEN_SPOTLIGHT as u32,
        Zone::Overview => harbor_studio::bridge::OPEN_WINDOW_OVERVIEW as u32,
        Zone::Tray => TRAY,
        Zone::Activity => ACTIVITY,
        Zone::Controls => CONTROLS,
    }
}

pub(super) struct Feed {
    session: Session,
    frame: Frame,
    local: Option<LocalMediaObserver>,
    system: Option<SystemMediaObserver>,
    track: Option<SystemMediaInfo>,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            session: Session::default(),
            frame: Frame::default(),
            local: LocalMediaObserver::start(),
            system: SystemMediaObserver::start(),
            track: None,
        }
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
    let active = |kind: StatusKind, text: String, short: String, progress: Option<f32>| Status {
        kind,
        text,
        short,
        progress: progress.map(|ratio| (ratio.clamp(0., 1.) * 100.).floor() as u8),
        active: true,
        beat: 0,
    };
    if frame.focus_alert_pending() {
        return active(StatusKind::Alert, Focus::complete_label(language).into(), "✓".into(), Some(1.));
    }
    let playing = track.filter(|media| media.playing);
    match frame.primary(playing.map(|media| media.playing)) {
        Some(item @ Activity::Download(_)) => {
            let text = frame.label(item, language).unwrap_or_default();
            let short = text.split_whitespace().last().unwrap_or("").to_owned();
            active(StatusKind::Download, text, short, frame.progress(item))
        }
        Some(item @ Activity::Focus) => {
            let text = frame.label(item, language).unwrap_or_default();
            let short = text.split_whitespace().last().unwrap_or("").to_owned();
            active(StatusKind::Focus, text, short, frame.progress(item))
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
                active(StatusKind::Media, media.title.clone(), "♫".into(), progress)
            }
            None => clock(),
        },
    }
}

fn attention(scene: &Scene) -> Option<&str> {
    scene.order.iter().copied().find(|slot| scene.needs_attention(*slot)).map(|slot| scene.name(slot))
}

pub(super) fn poll(ui: &mut Ui) -> bool {
    if ui.scene.smooth.is_none() || ui.action_log.is_some() || ui.polling != polling::Mode::Idle {
        return false;
    }
    let mut next = if ui.policy.pause_background_effects {
        ui.smooth_feed = None;
        clock()
    } else {
        let feed = ui.smooth_feed.get_or_insert_with(Feed::default);
        feed.frame = feed.session.poll(false).0;
        let local = feed.local.as_mut().and_then(LocalMediaObserver::poll);
        let external = feed.system.as_ref().and_then(SystemMediaObserver::latest);
        feed.track = if harbor_activity_island::prefer_local(
            local.as_ref().map(|track| track.playing),
            external.as_ref().map(|track| track.playing),
            feed.system.as_ref().is_some_and(SystemMediaObserver::pinned),
        ) { local } else { external };
        message(&feed.frame, feed.track.as_ref(), attention(&ui.scene), ui.prefs.language)
    };
    if next.kind == StatusKind::Media {
        let prev_beat = ui.scene.smooth.as_ref().map_or(0, |s| s.beat);
        next.beat = prev_beat.wrapping_add(1) % 4;
    }
    if ui.scene.smooth.as_ref() == Some(&next) {
        return false;
    }
    ui.scene.smooth = Some(next);
    true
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
            let destination = match job.source { Source::Wallpaper => 163, Source::Update => 165 };
            items.push(Entry::action(destination, job.label(language), Icon::Open));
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
            items.push(Entry::action(PLAY, format!("{label} · {}", track.title), Icon::Open));
            items.push(Entry::action(PREVIOUS, tr(language, "上一首", "上一首", "Previous"), Icon::Edge));
            items.push(Entry::action(NEXT, tr(language, "下一首", "下一首", "Next"), Icon::Edge));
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

pub(super) unsafe fn open(dock: HWND, id: u32) {
    let Some(area) = with(|ui| {
        if ui.action_log.is_some() { return None; }
        ui.scene.smooth_areas()?.buttons.into_iter()
            .find(|(zone, _)| button(*zone) == id).map(|(_, area)| area)
    }).flatten() else { return };
    let Some(rect) = input::screen_rect(dock, area) else { return };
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
            feed.session.command(Command::Toggle);
        } else if let Some(track) = feed.track.as_ref().filter(|track| Some(track.target) == target) {
            let action = match selected {
                PREVIOUS => MusicAction::Previous,
                NEXT => MusicAction::Next,
                _ if track.playing => MusicAction::Pause,
                _ => MusicAction::Resume,
            };
            if !feed.local.as_ref().is_some_and(|local| local.control(track.target, action)) {
                if let Some(system) = &feed.system {
                    system.control(track.target, action);
                }
            }
        }
        poll(ui);
    });
    refresh(dock);
}

#[cfg(test)]
mod tests {
    use super::*;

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
