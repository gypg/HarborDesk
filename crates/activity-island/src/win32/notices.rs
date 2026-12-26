use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Track,
    Audio,
    Confirmation,
    Care,
    Focus,
    Power,
}

pub(super) struct Toast {
    kind: Kind,
    pub text: String,
    pub accent: u32,
    pub is_check: bool,
    pub expires_at: Instant,
}

#[derive(Default)]
pub(super) struct Notices(Vec<Toast>);

impl Notices {
    pub fn push(&mut self, kind: Kind, text: String, accent: u32, is_check: bool, duration_ms: u64) {
        let now = Instant::now();
        self.0.retain(|item| item.kind != kind && item.expires_at > now);
        self.0.push(Toast {
            kind,
            text,
            accent,
            is_check,
            expires_at: now + Duration::from_millis(duration_ms),
        });
    }

    pub fn active(&self, now: Instant, reminder: bool) -> Option<&Toast> {
        if reminder {
            return None;
        }
        self.0
            .iter()
            .filter(|item| item.expires_at > now)
            .max_by_key(|item| item.kind)
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        let changed = self.0.iter().max_by_key(|item| item.kind).is_some_and(|item| item.expires_at <= now);
        self.0.retain(|item| item.expires_at > now);
        changed
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminders_block_all_toasts_and_stale_notices_never_reappear() {
        let mut notices = Notices::default();
        notices.push(Kind::Care, "water".into(), 0, false, 4500);
        notices.push(Kind::Focus, "done".into(), 0, false, 2400);
        notices.push(Kind::Confirmation, "ok".into(), 0, true, 1200);
        notices.push(Kind::Track, "song".into(), 0, false, 1200);
        let now = Instant::now();
        assert!(notices.active(now, true).is_none());
        let first = notices.active(now, false).unwrap();
        assert_eq!(first.kind, Kind::Focus);
        let deadline = first.expires_at;
        assert!(notices.expire(deadline));
        assert_eq!(notices.active(deadline, false).unwrap().kind, Kind::Care);
        assert_eq!(notices.0.len(), 1);
        assert!(notices.expire(now + Duration::from_secs(5)));
        assert!(notices.active(now, false).is_none());
    }

    #[test]
    fn audio_bursts_coalesce_without_overwriting_battery_warning() {
        let mut notices = Notices::default();
        notices.push(Kind::Power, "low".into(), 0, false, 4200);
        for volume in 1..=100 {
            notices.push(Kind::Audio, volume.to_string(), 0, false, 1600);
        }
        assert_eq!(notices.0.len(), 2);
        assert_eq!(notices.active(Instant::now(), false).unwrap().text, "low");
        assert_eq!(notices.0[1].text, "100");
        assert!(!notices.expire(Instant::now() + Duration::from_secs(2)));
        assert_eq!(notices.0.len(), 1);
    }
}
