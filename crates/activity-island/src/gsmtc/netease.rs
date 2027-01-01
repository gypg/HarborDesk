use super::{ExternalMediaSnapshot, MediaOrigin, MediaTimeline};
use std::time::{Duration, Instant};

#[cfg(any(windows, test))]
mod queue;

pub(super) fn source(lower: &str) -> bool {
    let file = lower.rsplit(['/', '\\']).next().unwrap_or_default();
    let program = file.strip_suffix(".exe").unwrap_or(file);
    if matches!(program, "cloudmusic" | "netease" | "netease.cloudmusic" | "neteasemusic" | "163music" | "music.163" | "网易云音乐") {
        return true;
    }
    program.split_once('!').is_some_and(|(package, app)| {
        (package.contains("cloudmusic") || package.contains("163music") || package.contains("neteasemusic"))
            && matches!(app, "cloudmusic" | "app" | "music" | "netease.cloudmusic")
    })
}

fn placeholder(text: &str) -> bool {
    let text = text.trim().trim_end_matches(['.', '…', '。']).trim_end();
    matches!(text, "" | "网易云音乐" | "網易雲音樂" | "加载中" | "載入中")
        || ["CloudMusic", "NetEase Cloud Music", "Loading"].iter().any(|name| text.eq_ignore_ascii_case(name))
}

fn caption(text: &str) -> Option<(String, String)> {
    let text = text.trim().replace(" – ", " - ").replace(" — ", " - ");
    let mut song = text.as_str();
    if let Some((prefix, suffix)) = song.rsplit_once(" - ") {
        if matches!(suffix.trim(), "网易云音乐" | "網易雲音樂") || suffix.trim().eq_ignore_ascii_case("NetEase Cloud Music") {
            song = prefix;
        }
    }
    let (title, artist) = song.rsplit_once(" - ")?;
    if placeholder(title) || placeholder(artist) || text.chars().any(char::is_control) { return None; }
    Some((title.trim().to_owned(), artist.trim().to_owned()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClockRole {
    Plain,
    Position,
    Duration,
}

fn clock(text: &str) -> Option<(ClockRole, u32)> {
    fn digits(part: &str, lengths: std::ops::RangeInclusive<usize>) -> Option<u32> {
        let mut value = 0;
        let mut length = 0;
        for digit in part.trim().chars() {
            length += 1;
            if length > *lengths.end() { return None; }
            value = value * 10 + match digit {
                '0'..='9' => digit as u32 - '0' as u32,
                '０'..='９' => digit as u32 - '０' as u32,
                _ => return None,
            };
        }
        lengths.contains(&length).then_some(value)
    }

    let mut text = text.trim();
    let mut role = ClockRole::Plain;
    for prefix in ["播放进度", "播放進度", "歌曲进度", "歌曲進度", "已播放", "总时长", "總時長"] {
        if let Some(value) = text.strip_prefix(prefix) {
            role = if matches!(prefix, "总时长" | "總時長") { ClockRole::Duration } else { ClockRole::Position };
            text = value.trim_start().trim_start_matches([':', '：']).trim_start();
            break;
        }
    }
    let (left, seconds) = text.rsplit_once([':', '：'])?;
    let seconds = digits(seconds, 2..=2)?;
    let (hours, minutes) = match left.split_once([':', '：']) {
        Some((hours, minutes)) => (digits(hours, 1..=2)?, digits(minutes, 2..=2).filter(|value| *value < 60)?),
        None => (0, digits(left, 1..=3)?),
    };
    (seconds < 60).then_some((role, hours * 3600 + minutes * 60 + seconds))
}

fn skip_pair<Button>(buttons: impl IntoIterator<Item = (String, Button)>) -> Option<[Button; 2]> {
    let mut previous = None;
    let mut next = None;
    for (name, button) in buttons {
        let slot = match name.trim() {
            "上一首" | "上一曲" | "Previous track" => &mut previous,
            "下一首" | "下一曲" | "Next track" => &mut next,
            _ => continue,
        };
        if slot.replace(button).is_some() { return None; }
    }
    Some([previous?, next?])
}

fn elapsed_pair(labels: &[String]) -> Option<(u32, u32)> {
    let mut single_count = 0;
    let mut fallback = None;
    let mut found = None;
    let mut previous = None;
    for label in labels {
        if matches!(label.trim(), "/" | "|" | "／" | "｜") { continue; }
        let combined = label.split_once(['/', '|', '／', '｜']);
        let pair = if let Some((left, right)) = combined {
            previous = None;
            clock(left).zip(clock(right))
        } else {
            let current = clock(label);
            single_count += usize::from(current.is_some());
            std::mem::replace(&mut previous, current).zip(current)
        };
        let Some(((start, position), (end, duration))) = pair else { continue };
        if start == ClockRole::Duration || end == ClockRole::Position || duration <= 1 || position > duration {
            continue;
        }
        if combined.is_none() && (start == ClockRole::Plain || end == ClockRole::Plain) {
            fallback = Some((position, duration));
            continue;
        }
        if found.is_some_and(|prior| prior != (position, duration)) { return None; }
        found = Some((position, duration));
    }
    found.or(fallback.filter(|_| single_count == 2))
}

fn same_artists(left: &str, right: &str) -> bool {
    let parts = |text: &str| text.split('/').map(str::trim).collect::<Vec<_>>().join("/");
    left.eq_ignore_ascii_case(right) || parts(left).eq_ignore_ascii_case(&parts(right))
}

#[derive(Clone, Default)]
pub(super) struct Reports {
    newest: i64,
    previous_song: i64,
    title: String,
    artist: String,
    album: String,
    id: Option<u64>,
}

impl Reports {
    pub(super) fn different_id(&self, track: &ExternalMediaSnapshot) -> bool {
        track.timeline.and_then(|clock| clock.netease_id)
            .zip(self.id).is_some_and(|(current, previous)| current != previous)
    }

    pub(super) fn observe(mut self, track: &mut ExternalMediaSnapshot) -> Option<Self> {
        let stamp = track.timeline.map_or(0, |clock| clock.reported_at);
        let id = track.timeline.and_then(|clock| clock.netease_id);
        if self.newest == 0 && stamp <= 0 && self.id.is_none() && id.is_none() {
            return None;
        }
        let changed = |old: &str, new: &str| !old.is_empty() && !new.is_empty() && !old.eq_ignore_ascii_case(new);
        let different_artist = changed(&self.artist, &track.artist) && !same_artists(&self.artist, &track.artist)
            && !primary_artist(&self.title, &self.artist, &track.title, &track.artist)
            && !primary_artist(&track.title, &track.artist, &self.title, &self.artist);
        if changed(&self.title, &track.title) || changed(&self.album, &track.album) || different_artist
            || self.different_id(track)
        {
            self = Self { newest: self.newest, previous_song: self.newest, ..Default::default() };
        }
        if !track.title.is_empty() { self.title.clone_from(&track.title); }
        if !track.artist.is_empty() { self.artist.clone_from(&track.artist); }
        if !track.album.is_empty() { self.album.clone_from(&track.album); }
        self.id = id.or(self.id);
        if stamp > 0 && stamp <= self.previous_song {
            track.timeline = None;
        }
        self.newest = self.newest.max(stamp);
        Some(self)
    }
}

fn primary_artist(title: &str, artist: &str, window_title: &str, credits: &str) -> bool {
    !title.is_empty() && title.eq_ignore_ascii_case(window_title) && !artist.is_empty()
        && credits.split_once('/').is_some_and(|(first, rest)| first.trim().eq_ignore_ascii_case(artist) && !rest.trim().is_empty())
}

fn merge(track: &mut ExternalMediaSnapshot, title: &str, artist: &str) -> bool {
    let partial = track.origin == MediaOrigin::System && primary_artist(&track.title, &track.artist, title, artist);
    if (!track.title.is_empty() && !track.title.eq_ignore_ascii_case(title))
        || (!track.artist.is_empty() && !partial && !same_artists(&track.artist, artist)) { return false; }
    if track.title.is_empty() || track.artist.is_empty() || partial {
        if track.origin == MediaOrigin::System { track.origin = MediaOrigin::Caption; }
        track.title = title.to_owned();
        track.artist = artist.to_owned();
    }
    true
}

pub(super) fn normalize(track: &mut ExternalMediaSnapshot) {
    if placeholder(&track.title) && (track.timeline.is_none() || placeholder(&track.artist)) {
        track.title.clear();
        track.artist.clear();
    } else if placeholder(&track.artist) {
        track.artist.clear();
        if let Some((title, artist)) = caption(&track.title) {
            track.title = title;
            track.artist = artist;
        }
    }
}

#[cfg(windows)]
mod windows_player {
    use super::*;
    use crate::media_volume::{active_cloudmusic, process_image};
    use crate::MusicAction;
    use std::collections::HashMap;
    use windows::{
        core::{BSTR, Interface},
        Win32::{
            Foundation::HWND,
            System::{Com::{CoCreateInstance, CLSCTX_INPROC_SERVER}, Variant::VARIANT},
            UI::Accessibility::{
                CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationInvokePattern,
                TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_InvokePatternId,
                UIA_IsEnabledPropertyId, UIA_IsInvokePatternAvailablePropertyId, UIA_LegacyIAccessibleValuePropertyId,
                UIA_NamePropertyId, UIA_ProcessIdPropertyId, UIA_ProgressBarControlTypeId, UIA_SliderControlTypeId,
                UIA_TextControlTypeId, UIA_ValueValuePropertyId,
            },
        },
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    mod progress;
    mod progress_bar;

    unsafe extern "system" fn collect(window: isize, param: isize) -> i32 {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid != 0 { (*(param as *mut Vec<(isize, u32)>)).push((window, pid)); }
        1
    }

    fn owns_window(window: isize, pid: u32) -> bool {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(window, &mut owner); }
        owner == pid
    }

    fn read_title(window: isize, pid: u32) -> Option<(String, String)> {
        if !owns_window(window, pid) { return None; }
        let mut buffer = [0u16; 512];
        let len = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
        if !(1..511).contains(&len) { return None; }
        caption(&String::from_utf16_lossy(&buffer[..len as usize]))
    }

    fn class_name(window: isize) -> String {
        let mut buffer = [0u16; 128];
        let length = unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
        String::from_utf16_lossy(&buffer[..length as usize])
    }

    fn player_class(class: &str, visible: bool) -> Option<bool> {
        if class == "OrpheusBrowserHost" { return Some(true); }
        (visible && !class.is_empty() && class != "icon" && !class.starts_with("MediaPlayer SMTC window - ")).then_some(false)
    }

    #[derive(Clone, PartialEq, Eq)]
    struct SongWindow {
        handle: isize,
        pid: u32,
        browser: bool,
        title: String,
        artist: String,
    }

    impl SongWindow {
        fn current(&self) -> bool {
            read_title(self.handle, self.pid).is_some_and(|(title, artist)| title == self.title && artist == self.artist)
        }

        fn visible(&self) -> bool {
            unsafe { IsWindowVisible(self.handle) != 0 && IsIconic(self.handle) == 0 }
        }
    }

    fn find_song(active: Option<&(u32, String)>) -> Option<SongWindow> {
        let mut windows = Vec::<(isize, u32)>::new();
        unsafe { EnumWindows(Some(collect), &mut windows as *mut _ as isize); }
        if let Some((owner, _)) = active {
            windows.sort_by_key(|(_, pid)| pid != owner);
        }
        let mut matched = HashMap::new();
        let mut candidates = Vec::<SongWindow>::new();
        for (window, pid) in windows {
            if !candidates.is_empty() && active.is_some_and(|(owner, _)| *owner != pid && candidates[0].pid == *owner) { break; }
            if !*matched.entry(pid).or_insert_with(|| process_image(pid).is_some_and(|image| match active {
                Some((_, path)) => &image == path,
                None => image.ends_with("\\cloudmusic.exe"),
            })) { continue; }
            let Some(browser) = player_class(&class_name(window), unsafe { IsWindowVisible(window) != 0 }) else { continue };
            let Some((title, artist)) = read_title(window, pid) else { continue };
            candidates.push(SongWindow { handle: window, pid, browser, title, artist });
        }
        let primary = candidates.iter().any(|song| song.browser);
        let mut matching = candidates.into_iter().filter(|song| song.browser == primary);
        let song = matching.next()?;
        matching.all(|other| other.pid == song.pid && other.title == song.title && other.artist == song.artist).then_some(song)
    }

    pub(crate) fn confirm_caption(track: &mut ExternalMediaSnapshot) -> bool {
        find_song(None).is_some_and(|song| merge(track, &song.title, &song.artist))
    }

    fn accessibility() -> Option<IUIAutomation> {
        unsafe {
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            let limits: IUIAutomation2 = automation.cast().ok()?;
            limits.SetConnectionTimeout(250).ok()?;
            limits.SetTransactionTimeout(350).ok()?;
            Some(automation)
        }
    }

    fn progress_labels(automation: &IUIAutomation, root: &IUIAutomationElement) -> Option<Vec<String>> {
        unsafe {
            let slider = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SliderControlTypeId.0)).ok()?;
            let bar = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ProgressBarControlTypeId.0)).ok()?;
            let meters = automation.CreateOrCondition(&slider, &bar).ok()?;
            let cache = automation.CreateCacheRequest().ok()?;
            let properties = [UIA_NamePropertyId, UIA_ValueValuePropertyId, UIA_LegacyIAccessibleValuePropertyId];
            for property in properties { cache.AddProperty(property).ok()?; }
            let nodes = root.FindAllBuildCache(TreeScope_Descendants, &meters, &cache).ok()?;
            let count = nodes.Length().ok()?;
            if !(1..=32).contains(&count) { return None; }
            let mut labels = Vec::new();
            for index in 0..count {
                let node = nodes.GetElement(index).ok()?;
                for property in properties {
                    let Ok(value) = node.GetCachedPropertyValue(property) else { continue };
                    let Ok(label) = BSTR::try_from(&value) else { continue };
                    let label = label.to_string();
                    if label.split_once(['/', '|', '／', '｜']).is_some_and(|(left, right)| clock(left).is_some() && clock(right).is_some()) {
                        labels.push(label);
                    }
                }
            }
            (!labels.is_empty()).then_some(labels)
        }
    }

    fn text_labels(automation: &IUIAutomation, root: &IUIAutomationElement) -> Option<Vec<String>> {
        unsafe {
            let text = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TextControlTypeId.0)).ok()?;
            let cache = automation.CreateCacheRequest().ok()?;
            cache.AddProperty(UIA_NamePropertyId).ok()?;
            let nodes = root.FindAllBuildCache(TreeScope_Descendants, &text, &cache).ok()?;
            let count = nodes.Length().ok()?;
            if !(1..=400).contains(&count) { return None; }
            let mut labels = Vec::with_capacity(count as usize);
            for index in 0..count {
                labels.push(nodes.GetElement(index).ok()?.CachedName().ok()?.to_string());
            }
            Some(labels)
        }
    }

    fn read_clock(automation: &IUIAutomation, root: &IUIAutomationElement) -> Option<MediaTimeline> {
        let labels = progress_labels(automation, root).or_else(|| text_labels(automation, root))?;
        let (position, duration) = elapsed_pair(&labels)?;
        Some(MediaTimeline {
            seek: None, position_secs: f64::from(position), duration_secs: f64::from(duration),
            netease_id: None, estimated: false,
            captured_at: Instant::now(), rate: 0.0, reported_at: 0, pending: None,
        })
    }

    fn buttons(automation: &IUIAutomation, root: &IUIAutomationElement, pid: u32) -> Option<[IUIAutomationElement; 2]> {
        unsafe {
            let button = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0)).ok()?;
            let invokes = automation.CreatePropertyCondition(UIA_IsInvokePatternAvailablePropertyId, &VARIANT::from(true)).ok()?;
            let filter = automation.CreateAndCondition(&button, &invokes).ok()?;
            let cache = automation.CreateCacheRequest().ok()?;
            for property in [UIA_NamePropertyId, UIA_ProcessIdPropertyId, UIA_IsEnabledPropertyId] {
                cache.AddProperty(property).ok()?;
            }
            let nodes = root.FindAllBuildCache(TreeScope_Descendants, &filter, &cache).ok()?;
            let count = nodes.Length().ok()?;
            if !(2..=160).contains(&count) { return None; }
            let mut candidates = Vec::new();
            for index in 0..count {
                let node = nodes.GetElement(index).ok()?;
                if node.CachedProcessId().ok()? as u32 == pid && node.CachedIsEnabled().ok()?.as_bool() {
                    candidates.push((node.CachedName().ok()?.to_string(), node));
                }
            }
            skip_pair(candidates)
        }
    }

    #[derive(Default)]
    pub(crate) struct Probe {
        automation: Option<IUIAutomation>,
        retry: Option<(SongWindow, Instant, Option<bool>)>,
        idle_until: Option<Instant>,
        queue: queue::Queue,
        progress: progress::Tracker,
        bar: progress_bar::Reader,
    }

    impl Probe {
        pub(crate) fn interrupt(&mut self) {
            self.progress = progress::Tracker::default();
        }

        pub(crate) fn supplement(&mut self, track: &mut ExternalMediaSnapshot, active: Option<&(u32, String)>) {
            if track.timeline.is_some() {
                self.interrupt();
                if track.title.is_empty() || track.artist.is_empty() {
                    let Some(song) = find_song(active) else { return };
                    if !merge(track, &song.title, &song.artist) { return; }
                }
                let id = self.queue.lookup(track).map(|recording| recording.id);
                if let Some(clock) = track.timeline.as_mut() { clock.netease_id = id; }
                return;
            }
            let Some(song) = find_song(active) else { return self.interrupt() };
            if !merge(track, &song.title, &song.artist) { return self.interrupt(); }
            let window = song.handle;
            let pid = song.pid;
            let audio = track.origin == MediaOrigin::Audio;
            let can_skip = if let Some((_, _, cached)) = self.retry.as_ref()
                .filter(|(last, until, skip)| *last == song && skip.is_some() == audio && Instant::now() < *until) {
                cached.unwrap_or(false)
            } else {
                if self.automation.is_none() { self.automation = accessibility(); }
                if !owns_window(window, pid) { return self.interrupt(); }
                let root = self.automation.as_ref().and_then(|automation| unsafe {
                    automation.ElementFromHandle(HWND(window as *mut _)).ok().map(|root| (automation, root))
                });
                let clock = root.as_ref().and_then(|(automation, root)| read_clock(automation, root));
                let can_skip = audio && root.as_ref().is_some_and(|(automation, root)| buttons(automation, root, pid).is_some());
                if !song.current() { return self.interrupt(); }
                self.retry = clock.is_none().then(|| (song.clone(), Instant::now() + Duration::from_secs(6), audio.then_some(can_skip)));
                track.timeline = clock;
                can_skip
            };
            if audio && can_skip {
                track.skip_window = Some((window, pid));
                track.actions = [Some(MusicAction::Previous), None, Some(MusicAction::Next)];
            }
            let Some(recording) = self.queue.lookup(track) else { return self.interrupt() };
            if let Some(clock) = track.timeline.as_mut() {
                clock.netease_id = Some(recording.id);
                return self.interrupt();
            }
            if !song.browser { return self.interrupt(); }
            let visible = song.visible();
            let key = progress::Key::new(song, recording, track);
            let now = Instant::now();
            let reading = self.bar.poll(&key, visible || self.progress.needs_reset_sample(&key));
            track.timeline = self.progress.update(key, track.playing, visible, reading, now);
        }

        pub(crate) fn skip(&self, track: &ExternalMediaSnapshot, action: MusicAction, sent: Instant) {
            let Some((window, pid)) = track.skip_window else { return };
            let Some(automation) = &self.automation else { return };
            if track.origin != MediaOrigin::Audio || !owns_window(window, pid) || sent.elapsed() >= Duration::from_secs(2) { return; }
            let Some((_, path)) = active_cloudmusic() else { return };
            if process_image(pid).as_ref() != Some(&path) { return; }
            unsafe {
                let Ok(root) = automation.ElementFromHandle(HWND(window as *mut _)) else { return };
                let Some([previous, next]) = buttons(automation, &root, pid) else { return };
                let button = match action {
                    MusicAction::Previous => previous,
                    MusicAction::Next => next,
                    _ => return,
                };
                let Ok(invoke) = button.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) else { return };
                if button.CurrentProcessId().ok() != Some(pid as i32) || !button.CurrentIsEnabled().is_ok_and(|state| state.as_bool()) { return; }
                if !read_title(window, pid).is_some_and(|(title, artist)| title == track.title && artist == track.artist) { return; }
                if sent.elapsed() < Duration::from_secs(2) { let _ = invoke.Invoke(); }
            }
        }

        pub(crate) fn audio_track(&mut self) -> Option<ExternalMediaSnapshot> {
            if self.idle_until.is_some_and(|until| Instant::now() < until) { return None; }
            let Some(active) = active_cloudmusic() else {
                let now = Instant::now();
                self.idle_until = (!self.progress.retain_audio_transition(now)).then_some(now + Duration::from_secs(2));
                self.automation = None;
                self.retry = None;
                return None;
            };
            let mut track = ExternalMediaSnapshot {
                target: 0, recording: 0, origin: MediaOrigin::Audio, source_id: "cloudmusic.exe".into(), platform: "网易云音乐".into(),
                title: String::new(), artist: String::new(), album: String::new(), playing: true,
                artwork: None, timeline: None, actions: [None; 3], preview_blocked: true, skip_window: None,
            };
            self.supplement(&mut track, Some(&active));
            Some(track)
        }
    }

    #[test]
    fn player_class_excludes_smtc_and_icon_even_with_a_parseable_title() {
        for visible in [false, true] {
            assert_eq!(player_class("MediaPlayer SMTC window - {test}", visible), None);
            assert_eq!(player_class("icon", visible), None);
            assert_eq!(player_class("OrpheusBrowserHost", visible), Some(true));
        }
        assert_eq!(player_class("STATIC", true), Some(false));
        assert_eq!(player_class("STATIC", false), None);
    }

    #[cfg(test)]
    mod live;
}

#[cfg(windows)]
pub(super) use windows_player::{confirm_caption, Probe};

#[cfg(all(windows, test))]
mod native_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_song_and_artist_but_never_uses_placeholder_titles() {
        for text in ["曲名 - 歌手", "曲名 – 歌手 - 网易云音乐", "曲名 — 歌手"] {
            assert_eq!(caption(text), Some(("曲名".into(), "歌手".into())));
        }
        for text in ["网易云音乐", "网易云音乐 - 首页", "加载中… - 网易云音乐", "歌名 - 网易云音乐", "Loading... - Artist"] {
            assert_eq!(caption(text), None);
        }
    }

    #[test]
    fn system_primary_artist_can_be_completed_only_for_the_same_song_and_first_credit() {
        assert!(primary_artist("海风", "甲", "海风", "甲 / 乙 / 丙"));
        assert!(!primary_artist("海风", "乙", "海风", "甲/乙"));
        assert!(!primary_artist("海风", "甲", "海风 Live", "甲/乙"));
        assert!(!primary_artist("海风", "甲", "海风", "甲乙/丙"));
        assert!(!primary_artist("", "甲", "海风", "甲/乙"));
    }

    #[test]
    fn cloud_skip_requires_one_exact_pair_of_transport_buttons() {
        let pair = |names: &[&str]| skip_pair(names.iter().enumerate().map(|(index, name)| (name.to_string(), index)));
        assert_eq!(pair(&["下一首", "播放", "上一首"]), Some([2, 0]));
        assert_eq!(pair(&["上一曲", "下一曲"]), Some([0, 1]));
        assert_eq!(pair(&["上一首", "下一首播放"]), None);
        assert_eq!(pair(&["上一首", "上一首", "下一首"]), None);
        assert_eq!(pair(&["下一曲"]), None);
    }

    #[test]
    fn labelled_progress_wins_over_playlist_durations_without_guessing_a_clock() {
        let parse = |labels: &[&str]| elapsed_pair(&labels.iter().map(|label| label.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["03:10", "04:12", "已播放 00:24", "总时长 03:10", "05:10"]), Some((24, 190)));
        assert_eq!(parse(&["已播放 00:24", "总时长 03:10", "已播放 00:26", "总时长 03:10"]), None);
        assert_eq!(parse(&["總時長 01:23", "已播放 03:00"]), None);
        assert_eq!(parse(&["03:10", "00:24", "04:12"]), None);
        assert_eq!(parse(&["已播放 ００ ：２４", "／", "總時長： ０３：１０"]), Some((24, 190)));
        assert_eq!(parse(&["播放进度：０:３:１２ / １:０３:１０"]), None);
    }

    #[test]
    fn never_pairs_a_partial_player_label_with_a_playlist_or_conflicting_display() {
        let parse = |labels: &[&str]| elapsed_pair(&labels.iter().map(|label| label.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["已播放 00:24", "03:10", "04:12"]), None);
        assert_eq!(parse(&["04:12", "00:24", "总时长 03:10"]), None);
        assert_eq!(parse(&["00:21/03:10", "已播放 00:24", "总时长 03:10"]), None);
        assert_eq!(parse(&["00:24/03:10", "已播放 00:24", "总时长 03:10"]), Some((24, 190)));
        assert_eq!(parse(&["已播放 00:24", "03:10"]), Some((24, 190)));
    }

    #[test]
    fn only_accepts_unambiguous_elapsed_and_total_labels() {
        let parse = |labels: &[&str]| elapsed_pair(&labels.iter().map(|label| label.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["00:24", "03:10"]), Some((24, 190)));
        assert_eq!(parse(&["00:24 / 03:10"]), Some((24, 190)));
        assert_eq!(parse(&["播放进度：00：24 ／ 03：10"]), Some((24, 190)));
        assert_eq!(parse(&["已播放 0:24", "总时长：3:10"]), Some((24, 190)));
        assert_eq!(parse(&["歌曲进度 01:02/03:04", "01:02/03:04"]), Some((62, 184)));
        assert_eq!(parse(&["歌曲进度 01:02/03:04", "01:04/03:04"]), None);
        assert_eq!(parse(&["歌曲列表 0:24/3:10"]), None);
        assert_eq!(parse(&["播放进度 32%", "03:10"]), None);
        assert_eq!(parse(&["03:10", "04:10", "00:24 | 03:10"]), Some((24, 190)));
        assert_eq!(parse(&["0:00:24", "／", "1:03:10"]), Some((24, 3790)));
        assert_eq!(parse(&["0:60:24 / 1:03:10"]), None);
        assert_eq!(parse(&["0:24/3:10", "0:22|3:11"]), None);
        for labels in [&["03:10", "01:01"][..], &["0:60", "02:00"], &["03:10", "歌曲", "04:10"], &["00:01", "02:00", "03:00"], &["00:00/00:00"]] {
            assert_eq!(parse(labels), None);
        }
    }
}
