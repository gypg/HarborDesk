use super::*;
use crate::scene::smooth::progress::{Source, Surface};

fn media_source(track: &SystemMediaInfo) -> Source {
    use harbor_activity_island::MediaOrigin;
    Source::Media {
        target: track.target,
        provider: track.platform.clone(),
        origin: match track.origin {
            MediaOrigin::System => 0,
            MediaOrigin::Caption => 1,
            MediaOrigin::Audio => 2,
        },
    }
}

fn source(
    kind: StatusKind,
    frame: &Frame,
    track: Option<&SystemMediaInfo>,
    surface: Surface,
) -> Option<Source> {
    if surface == Surface::Card && matches!(kind, StatusKind::Media | StatusKind::Idle) {
        if let Some(track) = track {
            return Some(media_source(track));
        }
    }
    match kind {
        StatusKind::Media => track.map(media_source),
        StatusKind::Download => match frame.primary(None) {
            Some(Activity::Download(identity)) => Some(Source::Download(identity)),
            _ => None,
        },
        StatusKind::Focus => Some(Source::Focus(frame.focus.minutes)),
        StatusKind::Alert if frame.focus_alert_pending() => {
            Some(Source::Complete(frame.focus.minutes))
        }
        _ => None,
    }
}

pub(in crate::window) fn prepare(ui: &mut Ui, view: View) -> bool {
    if ui.scene.smooth.is_none() {
        return false;
    }
    let goal = ui.live.as_ref().and_then(|_| {
        let (surface, rail, percent) = ui.scene.smooth_progress_rail(view)?;
        let status = ui.scene.smooth.as_ref()?;
        let feed = ui.smooth_feed.as_ref()?;
        let identity = source(status.kind, &feed.frame, feed.track.as_ref(), surface)?;
        Some(((surface, identity), rail, percent))
    });
    let reduced = ui.reduced || ui.policy.pause_background_effects;
    let contrast = ui.palette.is_some_and(|palette| palette.high_contrast);
    if let Some((key, rail, percent)) = goal {
        ui.scene.smooth_progress.retarget(
            Some(key),
            Some(percent),
            rail.width_px(view.dpi),
            reduced,
            contrast,
        )
    } else {
        ui.scene
            .smooth_progress
            .retarget(None, None, 0., reduced, contrast)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_media_card_uses_its_track_instead_of_the_idle_compact_source() {
        let frame = Frame::default();
        let track = SystemMediaInfo {
            target: 7,
            playing: false,
            ..Default::default()
        };
        assert_eq!(
            source(StatusKind::Idle, &frame, Some(&track), Surface::Card),
            Some(media_source(&track))
        );
        assert_eq!(
            source(StatusKind::Idle, &frame, Some(&track), Surface::Compact),
            None
        );
        assert_eq!(
            source(StatusKind::Media, &frame, Some(&track), Surface::Compact),
            Some(media_source(&track))
        );
    }

    #[test]
    fn text_updates_keep_identity_and_track_replacement_changes_it() {
        let frame = Frame::default();
        let mut track = SystemMediaInfo {
            target: 7,
            ..Default::default()
        };
        let before = source(StatusKind::Media, &frame, Some(&track), Surface::Card);
        track.title = "另一行文本".into();
        assert_eq!(
            source(StatusKind::Media, &frame, Some(&track), Surface::Card),
            before
        );
        track.target = 8;
        assert_ne!(
            source(StatusKind::Media, &frame, Some(&track), Surface::Card),
            before
        );
        assert_eq!(
            source(StatusKind::Media, &frame, Some(&track), Surface::Card),
            Some(media_source(&track))
        );
    }

    #[test]
    fn provider_and_origin_separate_equal_numeric_targets() {
        let frame = Frame::default();
        let mut track = SystemMediaInfo {
            target: 7,
            platform: "HarborDock".into(),
            ..Default::default()
        };
        let local = source(StatusKind::Media, &frame, Some(&track), Surface::Compact);
        track.platform = "Player".into();
        let external = source(StatusKind::Media, &frame, Some(&track), Surface::Compact);
        assert_ne!(local, external);
        track.origin = harbor_activity_island::MediaOrigin::Audio;
        assert_ne!(
            source(StatusKind::Media, &frame, Some(&track), Surface::Compact),
            external
        );
    }
}
