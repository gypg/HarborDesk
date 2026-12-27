use super::{ExternalMediaSnapshot, MediaOrigin, MediaTimeline};
use std::time::{Duration, Instant};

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

fn clock(text: &str) -> Option<u32> {
    let (left, seconds) = text.trim().rsplit_once(':')?;
    let (hours, minutes) = match left.split_once(':') {
        Some((hours, minutes)) if (1..=2).contains(&hours.len()) && hours.bytes().all(|digit| digit.is_ascii_digit())
            && minutes.len() == 2 && minutes.parse::<u32>().ok()? < 60 => (hours.parse::<u32>().ok()?, minutes),
        Some(_) => return None,
        None => (0, left),
    };
    if !(1..=3).contains(&minutes.len()) || seconds.len() != 2
        || !minutes.bytes().chain(seconds.bytes()).all(|digit| digit.is_ascii_digit()) { return None; }
    let seconds = seconds.parse::<u32>().ok()?;
    (seconds < 60).then_some(hours * 3600 + minutes.parse::<u32>().ok()? * 60 + seconds)
}

fn elapsed_pair(labels: &[String]) -> Option<(u32, u32)> {
    let separators = ['/', '|', '／', '｜'];
    let combined = labels.iter().any(|label| label.split_once(separators)
        .is_some_and(|(left, right)| clock(left).is_some() && clock(right).is_some()));
    let mut found = None;
    let mut previous = None;
    for label in labels {
        let current = clock(label);
        let pair = if combined {
            let Some((left, right)) = label.split_once(separators) else { continue };
            clock(left).zip(clock(right))
        } else {
            previous.zip(current)
        };
        if let Some((position, duration)) = pair.filter(|&(position, duration)| duration > 1 && position <= duration) {
            if found.is_some_and(|prior| prior != (position, duration)) { return None; }
            found = Some((position, duration));
        }
        if !matches!(label.trim(), "/" | "|" | "／" | "｜") { previous = current; }
    }
    found
}

fn merge(track: &mut ExternalMediaSnapshot, title: &str, artist: &str) -> bool {
    if (!track.title.is_empty() && !track.title.eq_ignore_ascii_case(title))
        || (!track.artist.is_empty() && !track.artist.eq_ignore_ascii_case(artist)) { return false; }
    if track.title.is_empty() || track.artist.is_empty() {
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
    use std::collections::HashMap;
    use windows::{
        core::Interface,
        Win32::{
            Foundation::HWND,
            System::{Com::{CoCreateInstance, CLSCTX_INPROC_SERVER}, Variant::VARIANT},
            UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2, TreeScope_Descendants,
                UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_TextControlTypeId},
        },
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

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

    struct SongWindow {
        handle: isize,
        pid: u32,
        title: String,
        artist: String,
    }

    fn find_song(active: Option<&(u32, String)>) -> Option<SongWindow> {
        let mut windows = Vec::<(isize, u32)>::new();
        unsafe { EnumWindows(Some(collect), &mut windows as *mut _ as isize); }
        if let Some((owner, _)) = active {
            windows.sort_by_key(|(_, pid)| pid != owner);
        }
        let mut matched = HashMap::new();
        let mut song: Option<SongWindow> = None;
        for (window, pid) in windows {
            if song.as_ref().is_some_and(|prior| prior.pid != pid && active.is_some_and(|(owner, _)| *owner == prior.pid)) { break; }
            if !*matched.entry(pid).or_insert_with(|| process_image(pid).is_some_and(|image| match active {
                Some((_, path)) => &image == path,
                None => image.ends_with("\\cloudmusic.exe"),
            })) { continue; }
            let Some((title, artist)) = read_title(window, pid) else { continue };
            if let Some(previous) = &song {
                if previous.pid != pid || previous.title != title || previous.artist != artist { return None; }
                continue;
            }
            song = Some(SongWindow { handle: window, pid, title, artist });
        }
        song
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

    fn read_clock(automation: &IUIAutomation, window: isize) -> Option<MediaTimeline> {
        unsafe {
            let root = automation.ElementFromHandle(HWND(window as *mut _)).ok()?;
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
            let (position, duration) = elapsed_pair(&labels)?;
            Some(MediaTimeline {
                seek: None, position_secs: f64::from(position), duration_secs: f64::from(duration),
                captured_at: Instant::now(), rate: 0.0, reported_at: 0, pending: None,
            })
        }
    }

    #[derive(Default)]
    pub(crate) struct Probe {
        automation: Option<IUIAutomation>,
        retry: Option<(isize, Instant)>,
        idle_until: Option<Instant>,
    }

    impl Probe {
        pub(crate) fn supplement(&mut self, track: &mut ExternalMediaSnapshot, active: Option<&(u32, String)>) {
            if !track.title.is_empty() && !track.artist.is_empty() && track.timeline.is_some() { return; }
            let Some(SongWindow { handle: window, pid, title, artist }) = find_song(active) else { return };
            if !merge(track, &title, &artist) || track.timeline.is_some() { return; }
            if self.retry.is_some_and(|(last, until)| last == window && Instant::now() < until) { return; }
            if self.automation.is_none() { self.automation = accessibility(); }
            if !owns_window(window, pid) { return; }
            let clock = self.automation.as_ref().and_then(|automation| read_clock(automation, window));
            if clock.is_none() {
                self.retry = Some((window, Instant::now() + Duration::from_secs(6)));
            } else if read_title(window, pid) == Some((title, artist)) {
                self.retry = None;
                track.timeline = clock;
            }
        }

        pub(crate) fn audio_track(&mut self) -> Option<ExternalMediaSnapshot> {
            if self.idle_until.is_some_and(|until| Instant::now() < until) { return None; }
            let Some(active) = active_cloudmusic() else {
                self.idle_until = Some(Instant::now() + Duration::from_secs(2));
                self.automation = None;
                return None;
            };
            let mut track = ExternalMediaSnapshot {
                target: 0, origin: MediaOrigin::Audio, source_id: "cloudmusic.exe".into(), platform: "网易云音乐".into(),
                title: String::new(), artist: String::new(), album: String::new(), playing: true,
                artwork: None, timeline: None, preview_actions: [None; 3],
            };
            self.supplement(&mut track, Some(&active));
            Some(track)
        }
    }
}

#[cfg(windows)]
pub(super) use windows_player::{confirm_caption, Probe};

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
    fn only_accepts_unambiguous_elapsed_and_total_labels() {
        let parse = |labels: &[&str]| elapsed_pair(&labels.iter().map(|label| label.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["00:24", "03:10"]), Some((24, 190)));
        assert_eq!(parse(&["00:24 / 03:10"]), Some((24, 190)));
        assert_eq!(parse(&["03:10", "04:10", "00:24 | 03:10"]), Some((24, 190)));
        assert_eq!(parse(&["0:00:24", "／", "1:03:10"]), Some((24, 3790)));
        assert_eq!(parse(&["0:60:24 / 1:03:10"]), None);
        assert_eq!(parse(&["0:24/3:10", "0:22|3:11"]), None);
        for labels in [&["03:10", "01:01"][..], &["0:60", "02:00"], &["03:10", "歌曲", "04:10"], &["00:01", "02:00", "03:00"], &["00:00/00:00"]] {
            assert_eq!(parse(labels), None);
        }
    }
}
