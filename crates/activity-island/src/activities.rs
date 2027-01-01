use crate::{
    channel::{process_created, wide, Handle, Mapping, Slot},
    Profile,
};
use harbor_app_preferences::{tr, Language};
use serde::{Deserialize, Serialize};
use std::{mem::size_of, ptr::null};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{Memory::*, SystemInformation::GetTickCount64, Threading::*},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activity {
    Media,
    Focus,
    Download(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Update,
    Wallpaper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: u64,
    pub source: Source,
    pub bytes: u64,
    pub total: u64,
    pid: u32,
    created: u64,
}

impl Transfer {
    fn alive(self) -> bool {
        if self.pid == std::process::id() {
            return process_created(unsafe { GetCurrentProcess() }) == Ok(self.created);
        }
        let process = Handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                self.pid,
            )
        });
        process.0 != 0
            && process_created(process.0) == Ok(self.created)
            && unsafe { WaitForSingleObject(process.0, 0) } == WAIT_TIMEOUT
    }

    pub fn progress(self) -> Option<f32> {
        (self.total != 0).then(|| (self.bytes as f64 / self.total as f64).min(1.0) as f32)
    }

    pub fn percent(self) -> Option<u8> {
        (self.total != 0).then(|| {
            (u128::from(self.bytes.min(self.total)) * 100 / u128::from(self.total)) as u8
        })
    }

    pub fn amount(self) -> String {
        if let Some(percent) = self.percent() {
            return format!("{percent}%");
        }
        if self.bytes < 1024 {
            return format!("{} B", self.bytes);
        }
        let mut value = self.bytes as f64;
        let mut unit = "B";
        for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
            if value < 1024. {
                break;
            }
            value /= 1024.;
            unit = next;
        }
        format!("{value:.1} {unit}")
    }

    pub fn label(self, language: Language) -> String {
        let kind = match self.source {
            Source::Update => tr(language, "更新", "更新", "Update"),
            Source::Wallpaper => tr(language, "壁纸", "桌布", "Wallpaper"),
        };
        format!("↓ {kind} {}", self.amount())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Focus {
    pub minutes: u16,
    pub seconds: u32,
    deadline: Option<u64>,
}

impl Default for Focus {
    fn default() -> Self {
        Self::new(25)
    }
}

impl Focus {
    fn new(minutes: u16) -> Self {
        Self {
            minutes,
            seconds: u32::from(minutes) * 60,
            deadline: None,
        }
    }

    pub fn running(self) -> bool {
        self.deadline.is_some()
    }

    pub fn progress(self) -> f32 {
        1.0 - self.seconds as f32 / (f32::from(self.minutes) * 60.0)
    }

    pub fn label(self, language: Language) -> String {
        let title = tr(language, "专注", "專注", "Focus");
        format!("{title} {:02}:{:02}", self.seconds / 60, self.seconds % 60)
    }

    pub fn complete_label(language: Language) -> &'static str {
        tr(
            language,
            "专注已完成 · 休息一下",
            "專注已完成 · 休息一下",
            "Focus complete · Take a break",
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub focus: Focus,
    pub downloads: Vec<Transfer>,
    choice: Option<Activity>,
    peek_until: u64,
    next_id: u64,
    alert_until: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Toggle,
    Reset,
    Preset(u16),
    Select(Option<Activity>),
    PeekPaused,
}

impl Frame {
    pub fn items(&self, media: bool) -> impl Iterator<Item = Activity> + '_ {
        self.downloads
            .iter()
            .map(|job| Activity::Download(job.id))
            .chain(self.focus.running().then_some(Activity::Focus))
            .chain(media.then_some(Activity::Media))
    }

    pub fn primary(&self, playing: Option<bool>) -> Option<Activity> {
        self.choice
            .filter(|item| {
                (*item != Activity::Media || playing == Some(true) || self.peek_until != 0)
                    && self.items(playing.is_some()).any(|live| live == *item)
            })
            .or_else(|| self.items(playing.is_some()).next())
    }

    pub fn label(&self, item: Activity, language: Language) -> Option<String> {
        match item {
            Activity::Media => None,
            Activity::Focus => Some(self.focus.label(language)),
            Activity::Download(id) => {
                let index = self.downloads.iter().position(|job| job.id == id)?;
                let label = self.downloads[index].label(language);
                Some(if self.downloads.len() > 1 {
                    format!("{} · {label}", index + 1)
                } else {
                    label
                })
            }
        }
    }

    pub fn progress(&self, item: Activity) -> Option<f32> {
        match item {
            Activity::Media => None,
            Activity::Focus => Some(self.focus.progress()),
            Activity::Download(id) => self.downloads.iter().find(|job| job.id == id)?.progress(),
        }
    }

    pub fn visible_progress(&self, item: Activity, media: Option<f32>) -> Option<f32> {
        let ratio = if item == Activity::Media {
            media
        } else {
            self.progress(item)
        }?;
        ratio.is_finite().then(|| ratio.clamp(0.0, 1.0))
    }

    pub fn focus_alert_pending(&self) -> bool {
        self.alert_until != 0
    }

    fn advance(&mut self, now: u64, can_present: bool) -> bool {
        if self.peek_until != 0 && now >= self.peek_until {
            self.choice = None;
            self.peek_until = 0;
        }
        if let Some(deadline) = self.focus.deadline {
            if now >= deadline {
                self.focus = Focus::new(self.focus.minutes);
                self.alert_until = deadline.saturating_add(5000);
                if self.choice == Some(Activity::Focus) {
                    self.choice = None;
                }
            }
        }
        let show = can_present && now < self.alert_until;
        if show || now >= self.alert_until {
            self.alert_until = 0;
        }
        show
    }

    fn snapshot(&self, now: u64) -> Self {
        let mut view = self.clone();
        if let Some(deadline) = view.focus.deadline {
            view.focus.seconds = deadline.saturating_sub(now).div_ceil(1000) as u32;
        }
        view
    }

    fn apply(&mut self, command: Command, now: u64) {
        self.peek_until = 0;
        match command {
            Command::PeekPaused => {
                self.choice = Some(Activity::Media);
                self.peek_until = now + 8000;
                return;
            }
            Command::Select(choice) => {
                self.choice = choice;
                return;
            }
            Command::Preset(minutes @ (15 | 25 | 45)) => self.focus = Focus::new(minutes),
            Command::Preset(_) => return,
            Command::Reset => self.focus = Focus::new(self.focus.minutes),
            Command::Toggle if self.focus.running() => {
                self.focus = self.snapshot(now).focus;
                self.focus.deadline = None;
            }
            Command::Toggle => {
                self.focus.deadline = Some(now + u64::from(self.focus.seconds) * 1000)
            }
        }
        self.alert_until = 0;
        self.choice = None;
    }
}

struct Shared {
    mapping: Mapping,
    gate: Handle,
}

unsafe impl Send for Shared {}

impl Shared {
    fn open(profile: &Profile) -> Option<Self> {
        let name = format!("Local\\HarborDock.LiveActivities.v1.{}", profile.key());
        let gate =
            Handle(unsafe { CreateMutexW(null(), 0, wide(&format!("{name}.lock")).as_ptr()) });
        if gate.0 == 0 {
            return None;
        }
        let object = Handle(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                size_of::<Slot>() as u32,
                wide(&name).as_ptr(),
            )
        });
        let mapping = Mapping::open(object, FILE_MAP_WRITE).ok()?;
        Some(Self { mapping, gate })
    }
}

struct Lock<'a>(&'a Handle);

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0 .0);
        }
    }
}

pub struct Session {
    shared: Option<Shared>,
    frame: Frame,
}

impl Default for Session {
    fn default() -> Self {
        let shared = Profile::default_profile()
            .ok()
            .and_then(|profile| Shared::open(&profile));
        Self {
            shared,
            frame: Frame::default(),
        }
    }
}

impl Session {
    pub fn open(profile: &Profile) -> Self {
        Self {
            shared: Shared::open(profile),
            frame: Frame::default(),
        }
    }

    fn update(&mut self, change: impl FnOnce(&mut Frame)) -> bool {
        let Some(shared) = &self.shared else {
            change(&mut self.frame);
            return true;
        };
        if !matches!(
            unsafe { WaitForSingleObject(shared.gate.0, 12) },
            WAIT_OBJECT_0 | WAIT_ABANDONED
        ) {
            return false;
        }
        let _lock = Lock(&shared.gate);
        let slot = shared.mapping.slot();
        let previous = slot
            .read()
            .ok()
            .and_then(|(_, bytes)| serde_json::from_slice::<Frame>(&bytes).ok())
            .unwrap_or_default();
        let mut next = previous.clone();
        change(&mut next);
        if previous != next
            && !serde_json::to_vec(&next).is_ok_and(|bytes| slot.write(&bytes).is_ok())
        {
            return false;
        }
        self.frame = next;
        true
    }

    pub fn poll(&mut self, can_present: bool) -> (Frame, bool) {
        let now = unsafe { GetTickCount64() };
        let mut finished = false;
        let ok = self.update(|state| {
            state.downloads.retain(|job| job.alive());
            finished = state.advance(now, can_present);
        });
        (self.frame.snapshot(now), ok && finished)
    }

    pub fn command(&mut self, command: Command) -> Frame {
        let now = unsafe { GetTickCount64() };
        self.update(|state| {
            state.advance(now, false);
            state.apply(command, now);
        });
        self.frame.snapshot(now)
    }
}

pub struct Download {
    session: Session,
    id: u64,
    last: Option<(u64, u64, u64)>,
}

impl Download {
    pub fn start(source: Source, bytes: u64, total: u64) -> Self {
        Self::register(Session::default(), source, bytes, total)
    }

    fn register(mut session: Session, source: Source, bytes: u64, total: u64) -> Self {
        let mut id = 0;
        let created = process_created(unsafe { GetCurrentProcess() }).unwrap_or_default();
        session.update(|state| {
            state.downloads.retain(|job| job.alive());
            if state.downloads.len() >= 16 {
                return;
            }
            id = state.next_id.wrapping_add(1).max(1);
            state.next_id = id;
            state.downloads.push(Transfer {
                id,
                source,
                bytes,
                total,
                pid: std::process::id(),
                created,
            });
        });
        Self {
            session,
            id,
            last: None,
        }
    }

    pub fn report(&mut self, bytes: u64, total: u64) {
        let now = unsafe { GetTickCount64() };
        if self.id == 0
            || self.last.is_some_and(|(time, prev, size)| {
                size == total
                    && (prev == bytes
                        || (now.saturating_sub(time) < 250
                            && (total == 0 || bytes < total)
                            && bytes > prev))
            })
        {
            return;
        }
        if self.session.update(|state| {
            if let Some(job) = state.downloads.iter_mut().find(|job| job.id == self.id) {
                job.bytes = bytes;
                job.total = total;
            }
        }) {
            self.last = Some((now, bytes, total));
        }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        if self.id == 0 {
            return;
        }
        for _ in 0..3 {
            if self.session.update(|state| {
                state.downloads.retain(|job| job.id != self.id);
                if state.choice == Some(Activity::Download(self.id)) {
                    state.choice = None;
                }
            }) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_activities_yield_without_losing_the_timer() {
        let mut state = Frame::default();
        state.apply(Command::Toggle, 100);
        state.apply(Command::Select(Some(Activity::Media)), 101);
        assert_eq!(state.primary(Some(true)), Some(Activity::Media));
        assert_eq!(state.primary(Some(false)), Some(Activity::Focus));
        state.downloads.push(Transfer {
            id: 1,
            source: Source::Update,
            bytes: 4,
            total: 8,
            pid: 0,
            created: 0,
        });
        assert_eq!(state.items(true).count(), 3);
        assert_eq!(state.primary(Some(false)), Some(Activity::Download(1)));
        state.downloads.clear();
        assert_eq!(state.primary(Some(false)), Some(Activity::Focus));
        assert_eq!(state.snapshot(8100).focus.seconds, 1492);
        state.apply(Command::Toggle, 8100);
        assert_eq!(state.snapshot(40800).focus.seconds, 1492);
        assert_eq!(state.primary(Some(false)), Some(Activity::Media));
    }

    #[test]
    fn hover_defers_but_never_replays_expired_focus() {
        let mut state = Frame::default();
        state.apply(Command::Toggle, 0);
        assert!(!state.advance(1_500_001, false));
        assert!(state.advance(1_501_000, true));
        assert!(!state.advance(1_501_001, true));
        state.apply(Command::Toggle, 2_000_000);
        assert!(!state.advance(3_500_001, false));
        assert!(!state.advance(3_505_000, true));
    }

    #[test]
    fn separate_studio_process_disappears_without_final_callback() {
        const CHILD: &str = "HARBORDOCK_TEST_ACTIVITY_PROFILE";
        if let Some(root) = std::env::var_os(CHILD) {
            let profile = Profile::open_in(root).unwrap();
            let download = Download::register(Session::open(&profile), Source::Update, 7, 10);
            std::mem::forget(download);
            return;
        }
        let root = std::env::temp_dir().join(format!("activity-child-{}", std::process::id()));
        let mut session = Session::open(&Profile::open_in(&root).unwrap());
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, root)
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::separate_studio_process_disappears_without_final_callback"
                )
                .split_once("::")
                .unwrap()
                .1,
            ])
            .output()
            .unwrap();
        assert!(result.status.success());
        session.update(|state| assert_eq!(state.downloads[0].bytes, 7));
        assert!(session.poll(true).0.downloads.is_empty());
    }

    #[test]
    fn simultaneous_downloads_restore_focus_and_never_share_progress() {
        let profile = Profile::open_in(
            std::env::temp_dir().join(format!("activity-bytes-{}", std::process::id())),
        )
        .unwrap();
        let mut island = Session::open(&profile);
        island.command(Command::Toggle);
        let mut update = Download::register(Session::open(&profile), Source::Update, 0, 100);
        let mut wallpaper = Download::register(Session::open(&profile), Source::Wallpaper, 0, 0);
        update.report(48, 100);
        wallpaper.report(1234, 0);
        let first = Activity::Download(update.id);
        let second = Activity::Download(wallpaper.id);
        let frame = island.poll(true).0;
        assert_eq!(frame.items(true).count(), 4);
        assert_eq!(frame.primary(Some(true)), Some(first));
        assert_eq!(frame.progress(first), Some(0.48));
        assert_eq!(frame.progress(second), None);
        assert_eq!(frame.visible_progress(first, Some(0.7)), Some(0.48));
        assert_eq!(frame.visible_progress(second, Some(0.7)), None);
        assert_eq!(
            frame.visible_progress(Activity::Media, Some(0.7)),
            Some(0.7)
        );
        assert_eq!(
            frame.visible_progress(Activity::Media, Some(f32::NAN)),
            None
        );
        assert_eq!(frame.downloads[1].bytes, 1234);
        assert_eq!(frame.downloads[1].amount(), "1.2 KB");
        assert_eq!(frame.downloads[1].percent(), None);
        let mut large = frame.downloads[0];
        large.bytes = u64::MAX - 1;
        large.total = u64::MAX;
        assert_eq!(large.percent(), Some(99));
        large.total = 1;
        assert_eq!(large.percent(), Some(100));
        island.command(Command::Select(Some(second)));
        drop(update);
        wallpaper.report(2000, 2000);
        let frame = island.poll(true).0;
        assert_eq!(frame.primary(Some(true)), Some(second));
        assert_eq!(frame.progress(first), None);
        assert_eq!(frame.progress(second), Some(1.0));
        drop(wallpaper);
        assert_eq!(
            island.poll(true).0.primary(Some(true)),
            Some(Activity::Focus)
        );
        assert_eq!(
            island.command(Command::PeekPaused).primary(Some(false)),
            Some(Activity::Media)
        );
        island.update(|state| {
            state.advance(u64::MAX - 1, false);
        });
        assert_eq!(island.poll(true).0.choice, None);
    }

    #[test]
    fn switching_surfaces_keeps_timer_and_claims_completion_once_per_profile() {
        let profile = Profile::open_in(
            std::env::temp_dir().join(format!("activity-switch-{}", std::process::id())),
        )
        .unwrap();
        let mut bar = Session::open(&profile);
        let mut island = Session::open(&profile);
        island.command(Command::Preset(15));
        island.command(Command::Toggle);
        drop(island);
        assert!(bar.poll(false).0.focus.running());
        let mut island = Session::open(&profile);
        assert_eq!(island.poll(false).0.focus.minutes, 15);
        bar.update(|state| state.focus.deadline = Some(unsafe { GetTickCount64() }));
        assert!(!bar.poll(false).1);
        assert!(island.poll(true).1);
        assert!(!bar.poll(true).1);
        let other = Profile::open_in(std::env::temp_dir().join("other-island")).unwrap();
        assert_eq!(Session::open(&other).poll(true), (Frame::default(), false));
    }
}
