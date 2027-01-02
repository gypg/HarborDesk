use super::*;
use crate::scene::smooth::{Card, Choice};

#[cfg(test)]
pub(super) mod tests;

fn media_card(track: &SystemMediaInfo, line: String, language: Language) -> Card {
    let title = if track.platform == "网易云音乐" && line != track.title && !track.artist.is_empty() {
        format!("{} · {}", track.title, track.artist)
    } else {
        track.title.clone()
    };
    let subtitle = if line != track.title {
        line
    } else if !track.artist.is_empty() {
        track.artist.clone()
    } else {
        track.platform.clone()
    };
    let progress = track
        .position_secs
        .zip(track.duration_secs)
        .filter(|(_, duration)| *duration > 0)
        .map(|(position, duration)| (position.min(duration).saturating_mul(100) / duration) as u8);
    let subtitle = if track.estimated {
        format!("{} · {}", tr(language, "估算", "估算", "Estimated"), subtitle.strip_prefix("≈ ").unwrap_or(&subtitle))
    } else { subtitle };
    Card {
        title,
        subtitle,
        progress,
        actions: track
            .actions
            .map(|action| action.map(|action| Choice::Media(track.target, action))),
        caption: tr(language, "请在播放器控制", "請在播放器控制", "Use player").into(),
    }
}

fn download_card(frame: &Frame, language: Language) -> Option<Card> {
    let Activity::Download(id) = frame.primary(None)? else { return None };
    let (index, job) = frame.downloads.iter().enumerate().find(|(_, job)| job.id == id)?;
    let source = match job.source {
        Source::Update => tr(language, "应用更新", "應用更新", "App update"),
        Source::Wallpaper => tr(language, "桌面壁纸", "桌面桌布", "Wallpaper"),
    };
    let count = frame.downloads.len();
    Some(Card {
        title: job.amount(),
        subtitle: if count > 1 { format!("{}/{} · {source}", index + 1, count) } else { source.into() },
        progress: job.percent(),
        actions: [None, Some(Choice::Open(download_destination(job.source))), None],
        caption: tr(language, "查看下载", "查看下載", "Downloads").into(),
    })
}

fn details(ui: &Ui) -> Option<Card> {
    let status = ui.scene.smooth.as_ref()?;
    let feed = ui.smooth_feed.as_ref()?;
    let language = ui.prefs.language;
    if status.kind == StatusKind::Download {
        return download_card(&feed.frame, language);
    }
    if matches!(status.kind, StatusKind::Media | StatusKind::Idle) {
        if let Some(track) = &feed.track {
            let mut line = if status.kind == StatusKind::Media {
                status.text.clone()
            } else {
                feed.media_text(track)
            };
            if track.platform == "网易云音乐" && line == track.title {
                if let Some(hint) = feed.system.as_ref().and_then(|system| system.lyric_status(track.target))
                    .and_then(|status| status.hint(language, track.origin == harbor_activity_island::MediaOrigin::Audio)) {
                    line = hint.into();
                }
            }
            return Some(media_card(track, line, language));
        }
    }
    let now = clock();
    let focus = feed.frame.focus;
    let mut title = status.text.clone();
    let mut subtitle = format!("{} · {}", now.short, now.text);
    let (action, caption) = match status.kind {
        StatusKind::Alert if !feed.frame.focus_alert_pending() => (
            Choice::Open(button(Zone::Overview)),
            tr(language, "窗口总览", "視窗總覽", "Overview"),
        ),
        _ => {
            if status.kind == StatusKind::Idle {
                title = subtitle;
                subtitle = focus.label(language);
            }
            let label = if focus.running() {
                tr(language, "暂停专注", "暫停專注", "Pause focus")
            } else {
                tr(language, "开始专注", "開始專注", "Start focus")
            };
            (Choice::Focus(focus.running()), label)
        }
    };
    Some(Card {
        title,
        subtitle,
        progress: status.progress,
        actions: [None, Some(action), None],
        caption: caption.into(),
    })
}

pub(super) fn update(ui: &mut Ui) -> bool {
    if !ui.scene.capsule.open() {
        return false;
    }
    if let Some(card) = details(ui) {
        return ui.scene.capsule.show(card);
    }
    ui.scene.capsule = Default::default();
    true
}

unsafe fn repaint(dock: HWND) {
    let reduced = with(|ui| {
        if ui.reduced {
            ui.scene.capsule.step(0., true);
        }
        ui.reduced
    }) == Some(true);
    if reduced {
        refresh(dock);
    } else {
        animate(dock);
    }
}

pub(super) unsafe fn toggle(dock: HWND) -> bool {
    let handled = with(|ui| {
        if ui.scene.capsule.close() {
            return true;
        }
        if !available(ui) || ui.live.is_none() || ui.edge.is_none() {
            return false;
        }
        if !ui.scene.smooth_areas().is_some_and(|areas| areas.can_expand) {
            return false;
        }
        let Some(card) = details(ui) else { return false };
        ui.selected = None;
        ui.scene.capsule.show(card)
    }) == Some(true);
    if handled {
        repaint(dock);
    }
    handled
}

pub(in crate::window) unsafe fn close(dock: HWND) {
    if with(|ui| ui.scene.capsule.close()) == Some(true) {
        repaint(dock);
    }
}

pub(in crate::window) unsafe fn activate(dock: HWND, choice: Choice) {
    if with(|ui| {
        available(ui)
            && ui.scene.capsule.ready().is_some_and(|card| {
                matches!(choice, Choice::More | Choice::Collapse) || card.actions.contains(&Some(choice))
            })
    }) != Some(true) {
        return;
    }
    match choice {
        Choice::More => {
            close(dock);
            popup(dock, ACTIVITY);
        }
        Choice::Collapse => close(dock),
        Choice::Open(id) => {
            close(dock);
            command(dock, id);
        }
        Choice::Focus(running) => {
            with(|ui| {
                let Some(feed) = &mut ui.smooth_feed else { return };
                let Some(session) = feed.session.as_mut() else { return };
                if session.poll(false).0.focus.running() == running {
                    session.command(Command::Toggle);
                }
                poll(ui);
            });
            refresh(dock);
        }
        Choice::Media(target, action) => {
            with(|ui| {
                let Some(feed) = &mut ui.smooth_feed else { return };
                if feed.track.as_ref().is_some_and(|track| {
                    track.target == target && track.actions.contains(&Some(action))
                }) {
                    feed.control(target, action);
                }
                poll(ui);
            });
            refresh(dock);
        }
    }
}

pub(in crate::window) unsafe fn key(dock: HWND, key: u32, repeat: bool) -> bool {
    if key == 77 && with(|ui| available(ui) && ui.edge.is_some()) == Some(true) {
        if !repeat {
            open(dock, ACTIVITY);
        }
        return true;
    }
    if with(|ui| ui.scene.capsule.open()) != Some(true) {
        return false;
    }
    match key {
        27 => close(dock),
        9 | 37..=40 => {
            let backwards = matches!(key, 37 | 38) || (key == 9 && GetKeyState(VK_SHIFT as i32) < 0);
            with(|ui| ui.scene.capsule.navigate(backwards));
            InvalidateRect(dock, null(), 0);
        }
        13 | 32 => {
            if !repeat {
                if let Some(choice) = with(|ui| ui.scene.capsule.selected).flatten() {
                    activate(dock, choice);
                }
            }
        }
        _ => return false,
    }
    true
}
