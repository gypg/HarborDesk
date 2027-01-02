use super::*;

const MAGIC: isize = 0x53344f31;
const LIMIT: u32 = 480;
const QUANTUM: u64 = 262144;
const TOTAL: u64 = 125829120;

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    kind: usize,
    sequence: u32,
}

impl State {
    fn next(self, operation: usize, value: isize) -> Option<Self> {
        match operation {
            kind @ (1 | 2) if self.kind == 0 && value == 0 => {
                Some(Self { kind, sequence: 0 })
            }
            3 if self.kind != 0 && self.sequence < LIMIT
                && value == (self.sequence + 1) as isize =>
            {
                Some(Self { sequence: self.sequence + 1, ..self })
            }
            4 if self.kind != 0 && value == 0 => Some(Self::default()),
            _ => None,
        }
    }

    fn snapshot(self) -> Result<(Frame, Option<SystemMediaInfo>), ()> {
        let mut frame = Frame::default();
        let track = match self.kind {
            0 => None,
            1 => Some(SystemMediaInfo {
                target: 0x53344f31,
                playing: true,
                title: "S4 自有离线元数据".into(),
                artist: "HarborDock QA".into(),
                position_secs: Some((self.sequence / 4).try_into().map_err(|_| ())?),
                duration_secs: Some(120),
                ..Default::default()
            }),
            2 => {
                let mut transfer = serde_json::from_str::<harbor_activity_island::activities::Transfer>(
                    r#"{"id":1,"source":"Wallpaper","bytes":0,"total":125829120,"pid":0,"created":0}"#,
                ).map_err(|_| ())?;
                transfer.bytes = u64::from(self.sequence) * QUANTUM;
                transfer.total = TOTAL;
                frame.downloads.push(transfer);
                None
            }
            _ => return Err(()),
        };
        Ok((frame, track))
    }
}

fn apply(ui: &mut Ui, operation: usize, value: isize) -> Result<(isize, bool), ()> {
    if !available(ui) || !ui.scene.shows_module(Module::Activity) {
        return Err(());
    }
    let feed = ui.smooth_feed.get_or_insert_with(Feed::default);
    if feed.session.is_some() || feed.local.is_some() || feed.system.is_some()
        || feed.selection.is_some()
    {
        return Err(());
    }
    let next = feed.owned.next(operation, value).ok_or(())?;
    let (frame, track) = next.snapshot()?;
    feed.frame = frame;
    feed.track = track;
    feed.feedback = None;
    feed.wheel = MediaWheel::default();
    feed.owned = next;
    let reply = if operation == 3 { next.sequence as isize } else { next.kind as isize };
    Ok((reply, sync_status(ui)))
}

fn private_replay() -> bool {
    telemetry::content::active()
        && std::env::var_os("HARBORDOCK_CONTENT_PROBE").as_deref()
            == Some(std::ffi::OsStr::new("owned-private-v1"))
        && std::env::var_os("HARBORDOCK_REPLAY_INPUT").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        && telemetry::content::private_desktop().is_ok()
}

pub(super) unsafe fn layout(dock: HWND, operation: WPARAM, value: LPARAM) -> LRESULT {
    use harbor_app_preferences::smooth_layout::{DEFAULT_ITEMS, DEFAULT_ORDER};
    if !private_replay() {
        return -2;
    }
    if operation == 0 && value == 0 {
        return 0x53344c31;
    }
    if operation != 1 || !matches!(value, 0 | 1) {
        return -2;
    }
    let mut order = DEFAULT_ORDER;
    if value == 1 {
        order.reverse();
    }
    let Some(Some(changed)) = with(|ui| {
        if !available(ui) || ui.live.is_none() {
            return None;
        }
        let changed = ui.scene.section_order != order;
        if changed {
            ui.scene.set_smooth_layout(order, Vec::new(), DEFAULT_ITEMS.to_vec());
        }
        Some(changed)
    }) else {
        return -2;
    };
    if changed {
        unsafe { refresh(dock) };
    }
    value
}

pub(super) unsafe fn dispatch(dock: HWND, operation: WPARAM, value: LPARAM) -> LRESULT {
    if !private_replay() {
        return -2;
    }
    if operation == 0 {
        return if value == 0 { MAGIC } else { -2 };
    }
    let Some(Ok((reply, changed))) = with(|ui| apply(ui, operation, value)) else {
        return -2;
    };
    if changed {
        unsafe { refresh(dock) };
    }
    reply
}

pub(super) fn query(ui: &Ui, selector: usize) -> isize {
    if selector == 12 {
        return MAGIC;
    }
    let Some(feed) = &ui.smooth_feed else {
        return -2;
    };
    match selector {
        13 => feed.owned.kind as isize,
        14 => feed.owned.sequence as isize,
        15 => ui.scene.smooth.as_ref().and_then(|status| status.progress).map_or(-1, isize::from),
        16 => match feed.owned.kind {
            1 => feed.track.as_ref().and_then(|track| track.position_secs)
                .and_then(|position| position.try_into().ok()).unwrap_or(-2),
            2 => feed.frame.downloads.first().and_then(|transfer| transfer.bytes.try_into().ok())
                .unwrap_or(-2),
            _ => -1,
        },
        17 | 18 => ui.scene.smooth_progress.sample_px().map_or(-1, |(value, target)| {
            let sample = if selector == 17 { value } else { target };
            (sample * 100.).round() as isize
        }),
        _ => -2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_is_single_owner_bounded_and_never_repaired() {
        let idle = State::default();
        assert!(idle.next(3, 1).is_none());
        let mut state = idle.next(1, 0).unwrap();
        assert!(state.next(2, 0).is_none());
        assert!(state.next(3, 2).is_none());
        for sequence in 1..=LIMIT {
            state = state.next(3, sequence as isize).unwrap();
            assert!(state.next(3, sequence as isize).is_none());
        }
        assert!(state.next(3, LIMIT as isize + 1).is_none());
        let cleared = state.next(4, 0).unwrap();
        assert_eq!(cleared.kind, 0);
        assert_eq!(cleared.sequence, 0);
    }

    #[test]
    fn snapshots_are_owned_dtos_without_a_live_activity_session() {
        let (frame, track) = State { kind: 1, sequence: 240 }.snapshot().unwrap();
        let track = track.unwrap();
        assert!(frame.downloads.is_empty());
        assert!(track.playing);
        assert_eq!(track.position_secs, Some(60));
        assert_eq!(track.duration_secs, Some(120));
        let (frame, track) = State { kind: 2, sequence: 240 }.snapshot().unwrap();
        assert!(track.is_none());
        assert_eq!(frame.downloads.len(), 1);
        assert_eq!(frame.downloads[0].bytes, TOTAL / 2);
        assert_eq!(frame.downloads[0].percent(), Some(50));
        assert_eq!(frame.primary(None), Some(Activity::Download(1)));
    }
}
