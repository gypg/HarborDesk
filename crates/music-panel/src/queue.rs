//! Platform-independent queue/playback coordination, exercised with a fake
//! transport and temporary silent-WAV files.

use harbor_music_library::{AddReport, MusicLibrary, Track};
use harbor_music_playback::{PlaybackEventKind, PlaybackStatus};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Small adapter boundary so queue behavior can be tested without opening an
/// audio device or starting the Windows Media Foundation runtime.
pub trait AudioTransport {
    fn open(&mut self, path: &Path) -> Result<(), String>;
    fn play(&mut self) -> Result<(), String>;
    fn pause(&mut self) -> Result<(), String>;
    fn resume(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Result<Option<PlaybackEventKind>, String>;
    fn status(&self) -> PlaybackStatus;
    /// Sample the backend's media clock, without polling decoder events.
    /// Transports without a media clock may keep the default implementation.
    fn position_ms(&mut self) -> Option<u64> {
        None
    }
    fn stop(&mut self) -> Result<(), String> {
        self.close();
        Ok(())
    }
    fn activity_ended(&self) -> u64 {
        0
    }
    fn activity_warning(&self) -> Option<&str> {
        None
    }
    fn stream_evidence(&self)->Option<serde_json::Value>{None}
    fn close(&mut self);
}

/// Persistent queue plus its selected and actively playing track. The queue
/// owns no media files; removal delegates only to `MusicLibrary`.
pub struct MusicQueue<P: AudioTransport> {
    library: MusicLibrary,
    player: P,
    selected_id: Option<String>,
    active_id: Option<String>,
    playback_generation: u64,
    failure_count: usize,
    failure_limit: usize,
    failed_ids: HashSet<String>,
    status_text: String,
}

impl<P: AudioTransport> MusicQueue<P> {
    pub fn open_default(player: P) -> Result<Self, String> {
        let library = MusicLibrary::open_default().map_err(|error| error.to_string())?;
        Ok(Self::from_library(library, player))
    }

    pub fn open_in(profile_dir: impl AsRef<Path>, player: P) -> Result<Self, String> {
        let library = MusicLibrary::open_in(profile_dir).map_err(|error| error.to_string())?;
        Ok(Self::from_library(library, player))
    }

    fn from_library(library: MusicLibrary, player: P) -> Self {
        let selected_id = library.current().map(|track| track.id().to_owned());
        let mut queue = Self {
            library,
            player,
            selected_id,
            active_id: None,
            playback_generation: 0,
            failure_count: 0,
            failure_limit: 0,
            failed_ids: HashSet::new(),
            status_text: "队列已就绪。选择曲目后按“播放选中曲目”。".into(),
        };
        if queue.library.tracks().is_empty() {
            queue.status_text = "队列为空。添加本地音频文件开始播放。".into();
        }
        queue
    }

    pub fn stream_evidence(&self)->Option<serde_json::Value>{self.player.stream_evidence()}
    pub fn tracks(&self) -> &[Track] {
        self.library.tracks()
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active_id.as_deref()
    }

    pub(crate) fn playback_generation(&self) -> u64 {
        self.playback_generation
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn show_error(&mut self, message: impl Into<String>) {
        self.status_text = message.into();
    }

    pub fn playback_status(&self) -> PlaybackStatus {
        self.player.status()
    }

    pub(crate) fn transport(&self) -> &P {
        &self.player
    }

    pub fn position_ms(&mut self) -> Option<u64> {
        self.player.position_ms()
    }

    /// Only Loading and Playing need the UI's short event-poll timer.
    pub fn needs_poll(&self) -> bool {
        matches!(
            self.player.status(),
            PlaybackStatus::Loading | PlaybackStatus::Playing
        )
    }

    pub fn select_index(&mut self, index: usize) -> Result<(), String> {
        let track_id = self
            .library
            .tracks()
            .get(index)
            .map(|track| track.id().to_owned())
            .ok_or_else(|| "请选择队列中的有效曲目。".to_string())?;
        let track = self
            .library
            .select(&track_id)
            .map_err(|error| error.to_string())?;
        self.selected_id = Some(track.id().to_owned());
        if self.active_id.as_deref() == Some(track.id()) {
            let label = match self.player.status() {
                PlaybackStatus::Playing => "正在播放",
                PlaybackStatus::Paused => "已暂停",
                PlaybackStatus::Loading => "正在加载",
                _ => "已选中",
            };
            self.status_text = self.active_title(label);
        } else {
            self.status_text = format!(
                "已选中：{}。按“播放选中曲目”开始。",
                display_title(&track, self.library.tracks())
            );
        }
        Ok(())
    }

    pub fn refresh(&mut self) -> Result<(), String> {
        self.library.reload().map_err(|error| error.to_string())?;
        if self
            .selected_id
            .as_deref()
            .is_some_and(|id| !self.library.tracks().iter().any(|track| track.id() == id))
        {
            self.selected_id = self.library.current().map(|track| track.id().to_owned());
        }
        if self
            .active_id
            .as_deref()
            .is_some_and(|id| !self.library.tracks().iter().any(|track| track.id() == id))
        {
            self.player.close();
            self.active_id = None;
            self.failed_ids.clear();
            self.failure_count = 0;
        }
        self.status_text = if self.library.tracks().is_empty() {
            "队列为空。添加本地音频文件开始播放。".into()
        } else {
            format!("已刷新队列，共 {} 首。", self.library.tracks().len())
        };
        Ok(())
    }

    pub fn add_files<I, T>(&mut self, paths: I) -> Result<AddReport, String>
    where
        I: IntoIterator<Item = T>,
        T: AsRef<Path>,
    {
        let report = self
            .library
            .add_selected_files(paths)
            .map_err(|error| error.to_string())?;
        self.status_text = format!(
            "已添加 {} 首；重复 {}、不支持 {}、无法读取/无效 {}。",
            report.added,
            report.duplicates,
            report.unsupported,
            report.non_absolute
                + report.non_local
                + report.not_regular_files
                + report.unreadable
                + report.non_unicode
                + report.path_too_long,
        );
        if self.selected_id.is_none() {
            self.selected_id = self.library.current().map(|track| track.id().to_owned());
        }
        Ok(report)
    }

    pub fn remove_selected(&mut self) -> Result<Option<Track>, String> {
        let Some(id) = self.selected_id.clone() else {
            self.status_text = "请先选择要从队列移除的曲目。".into();
            return Ok(None);
        };
        let removed_active_track = self.active_id.as_deref() == Some(id.as_str());
        let removed = self
            .library
            .remove(&id)
            .map_err(|error| error.to_string())?;
        if removed_active_track {
            self.player.close();
            self.active_id = None;
            self.failed_ids.clear();
            self.failure_count = 0;
        }
        self.selected_id = self.library.current().map(|track| track.id().to_owned());
        self.status_text = format!(
            "已从播放队列移除：{}。本地音频文件保持不变。",
            display_title(&removed, self.library.tracks())
        );
        Ok(Some(removed))
    }

    pub fn play_selected(&mut self) -> Result<(), String> {
        let Some(id) = self.selected_id.clone() else {
            self.status_text = "请先添加并选择一首曲目。".into();
            return Ok(());
        };
        self.play_by_id(&id)
    }

    pub(crate) fn play_by_id(&mut self, id: &str) -> Result<(), String> {
        self.library
            .select(id)
            .map_err(|error| error.to_string())?;
        self.selected_id = Some(id.to_owned());
        self.failure_count = 0;
        self.failed_ids.clear();
        self.failure_limit = self.library.tracks().len();
        self.start_track(id)
    }

    pub fn toggle_pause(&mut self) -> Result<(), String> {
        match self.player.status() {
            PlaybackStatus::Playing => {
                self.player.pause()?;
                self.status_text = self.active_title("已暂停");
            }
            PlaybackStatus::Paused => {
                self.player.resume()?;
                self.status_text = self.active_title("继续播放");
            }
            PlaybackStatus::Loading => {
                self.status_text = "音频正在加载，请稍候。".into();
            }
            PlaybackStatus::Empty | PlaybackStatus::Failed => {
                self.status_text = "请先选择曲目并开始播放。".into();
            }
            PlaybackStatus::Ready | PlaybackStatus::Stopped | PlaybackStatus::Ended => {
                self.status_text = self.active_title("曲目已就绪");
            }
        }
        Ok(())
    }

    pub fn previous(&mut self) -> Result<(), String> {
        self.navigate(false)
    }

    pub fn next(&mut self) -> Result<(), String> {
        self.navigate(true)
    }

    /// A system media button acts on the playing track even if the user has
    /// highlighted another row in the panel since starting playback.
    pub(crate) fn navigate_playing(&mut self, forward: bool) -> Result<(), String> {
        let Some(id) = self.active_id.as_deref() else {
            return Ok(());
        };
        if self.selected_id.as_deref() != Some(id) {
            self.library.select(id).map_err(|e| e.to_string())?;
            self.selected_id = Some(id.to_owned());
        }
        self.navigate(forward)
    }

    /// Process a single asynchronous decoder event. The Win32 owner calls this
    /// only while the one-shot UI timer is armed for Loading/Playing.
    pub fn poll_once(&mut self) -> Result<(), String> {
        self.poll_changed().map(|_| ())
    }

    pub(crate) fn poll_changed(&mut self) -> Result<bool, String> {
        let Some(event) = self.player.poll()? else {
            return Ok(false);
        };
        match event {
            PlaybackEventKind::Ready => {
                if let Err(error) = self.player.play() {
                    self.skip_failed_track(error);
                } else {
                    self.failure_count = 0;
                    self.failed_ids.clear();
                    self.status_text = self.active_title("正在播放");
                }
            }
            PlaybackEventKind::Ended => {
                self.failure_count = 0;
                self.failed_ids.clear();
                if let Some(active_id) = self.active_id.clone() {
                    self.library
                        .select(&active_id)
                        .map_err(|error| error.to_string())?;
                    self.selected_id = Some(active_id);
                }
                self.navigate(true)?;
            }
            PlaybackEventKind::Failed(error) => self.skip_failed_track(error),
        }
        Ok(true)
    }

    pub(crate) fn activity_ended(&self) -> u64 {
        self.player.activity_ended()
    }

    pub(crate) fn activity_warning(&self) -> Option<&str> {
        self.player.activity_warning()
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.player.stop()?;
        self.status_text = self.active_title("已停止");
        Ok(())
    }

    pub fn close(&mut self) {
        self.player.close();
        self.active_id = None;
        self.failed_ids.clear();
        self.failure_count = 0;
    }

    fn navigate(&mut self, forward: bool) -> Result<(), String> {
        let next = if forward {
            self.library.next()
        } else {
            self.library.previous()
        }
        .map_err(|error| error.to_string())?;
        let Some(track) = next else {
            self.player.close();
            self.active_id = None;
            self.selected_id = None;
            self.failure_count = 0;
            self.failed_ids.clear();
            self.status_text = "队列为空。添加本地音频文件开始播放。".into();
            return Ok(());
        };
        self.selected_id = Some(track.id().to_owned());
        self.failure_count = 0;
        self.failed_ids.clear();
        self.failure_limit = self.library.tracks().len();
        self.start_track(track.id())
    }

    fn start_track(&mut self, id: &str) -> Result<(), String> {
        let Some(track) = self
            .library
            .tracks()
            .iter()
            .find(|track| track.id() == id)
            .cloned()
        else {
            self.player.close();
            self.active_id = None;
            self.status_text = "所选曲目已不在播放队列中，请刷新。".into();
            return Ok(());
        };
        self.player.close();
        self.active_id = Some(track.id().to_owned());
        self.status_text = format!("正在加载：{}", display_title(&track, self.library.tracks()));
        self.playback_generation = self.playback_generation.wrapping_add(1);
        match self.player.open(track.path()) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.skip_failed_track(error);
                Ok(())
            }
        }
    }

    fn skip_failed_track(&mut self, mut error: String) {
        let mut last_title = "当前曲目".to_string();
        let mut visited = 0usize;
        loop {
            if let Some(id) = self.active_id.take() {
                last_title = self
                    .library
                    .tracks()
                    .iter()
                    .find(|track| track.id() == id)
                    .map(|track| display_title(track, self.library.tracks()))
                    .unwrap_or_else(|| "当前曲目".into());
                self.failed_ids.insert(id);
            }
            self.player.close();
            self.failure_count = self.failure_count.saturating_add(1);
            let current_limit = self.library.tracks().len();
            self.failure_limit = if self.failure_limit == 0 {
                current_limit
            } else {
                self.failure_limit.min(current_limit)
            };
            if self.failure_count >= self.failure_limit || self.failure_limit == 0 {
                self.status_text = format!(
                    "跳过 {} 失败：{}。队列中的曲目已尝试完毕。",
                    last_title, error
                );
                return;
            }

            let next = match self.library.next() {
                Ok(Some(track)) => track,
                Ok(None) => {
                    self.status_text =
                        format!("跳过 {}：{}。队列中没有可播放曲目。", last_title, error);
                    return;
                }
                Err(navigation_error) => {
                    self.status_text = format!(
                        "播放失败：{}；切换下一首失败：{}。",
                        error, navigation_error
                    );
                    return;
                }
            };
            if self.failed_ids.contains(next.id()) {
                visited = visited.saturating_add(1);
                if visited >= current_limit {
                    self.status_text =
                        format!("跳过 {}：{}。没有其他未尝试曲目。", last_title, error);
                    return;
                }
                continue;
            }

            self.selected_id = Some(next.id().to_owned());
            self.active_id = Some(next.id().to_owned());
            self.status_text = format!("跳过 {}：{}。正在尝试下一首…", last_title, error);
            self.playback_generation = self.playback_generation.wrapping_add(1);
            match self.player.open(next.path()) {
                Ok(()) => return,
                Err(open_error) => error = open_error,
            }
        }
    }

    fn active_title(&self, prefix: &str) -> String {
        self.active_id
            .as_deref()
            .and_then(|id| self.library.tracks().iter().find(|track| track.id() == id))
            .map(|track| {
                format!(
                    "{}：{}",
                    prefix,
                    display_title(track, self.library.tracks())
                )
            })
            .unwrap_or_else(|| prefix.into())
    }
}

fn display_title(track: &Track, all_tracks: &[Track]) -> String {
    let count = all_tracks
        .iter()
        .filter(|candidate| candidate.title().eq_ignore_ascii_case(track.title()))
        .count();
    if count <= 1 {
        return track.title().to_owned();
    }
    let parent = track
        .path()
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "本地目录".into());
    format!("{} — {}", track.title(), parent)
}

pub(crate) fn display_track_title(track: &Track, all_tracks: &[Track]) -> String {
    display_title(track, all_tracks)
}

/// Construct an isolated queue using a valid local silent WAV. This does not
/// inspect or change the process's real LOCALAPPDATA value.
pub(crate) fn self_check() -> Result<(), String> {
    let temp = TempDir::new()?;
    let local_app_data = temp.0.join("LOCALAPPDATA");
    let profile = local_app_data.join("HarborDesk").join("Music");
    let media = temp.0.join("media").join("self-check.wav");
    let next_media = temp.0.join("media").join("next.wav");
    fs::create_dir_all(media.parent().unwrap()).map_err(|error| error.to_string())?;
    write_silent_wav(&media).map_err(|error| error.to_string())?;
    write_silent_wav(&next_media).map_err(|error| error.to_string())?;

    let mut queue = MusicQueue::open_in(&profile, CheckTransport::default())?;
    if !queue.tracks().is_empty() || queue.needs_poll() {
        return Err("new isolated queue must be empty and idle".into());
    }
    let report = queue.add_files([&media, &next_media])?;
    if report.added != 2 || queue.tracks().len() != 2 {
        return Err("isolated silent-WAV queue import failed".into());
    }
    let expected_next_id = queue.tracks()[1].id().to_owned();
    queue.play_selected()?;
    if !queue.needs_poll() {
        return Err("loading playback must arm event polling".into());
    }
    queue.poll_once()?;
    if queue.playback_status() != PlaybackStatus::Playing || !queue.needs_poll() {
        return Err("ready silent-WAV track did not enter Playing".into());
    }
    queue.toggle_pause()?;
    if queue.playback_status() != PlaybackStatus::Paused || queue.needs_poll() {
        return Err("paused playback must stop event polling".into());
    }
    queue.toggle_pause()?;
    queue.poll_once()?;
    if queue.active_id() != Some(expected_next_id.as_str()) || !queue.needs_poll() {
        return Err("natural completion must advance to the next queued silent WAV".into());
    }
    queue.close();
    if queue.needs_poll() {
        return Err("closing the queue must stop playback event polling".into());
    }
    let original = fs::read(&next_media).map_err(|error| error.to_string())?;
    let removed = queue.remove_selected()?.ok_or("queue removal failed")?;
    if removed.path() != fs::canonicalize(&next_media).map_err(|error| error.to_string())?
        || fs::read(removed.path()).map_err(|error| error.to_string())? != original
    {
        return Err("removing a queue entry changed its media file".into());
    }
    Ok(())
}

struct CheckTransport {
    status: PlaybackStatus,
    events: std::collections::VecDeque<PlaybackEventKind>,
}

impl Default for CheckTransport {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Empty,
            events: std::collections::VecDeque::new(),
        }
    }
}

impl AudioTransport for CheckTransport {
    fn open(&mut self, _: &Path) -> Result<(), String> {
        self.status = PlaybackStatus::Loading;
        self.events
            .extend([PlaybackEventKind::Ready, PlaybackEventKind::Ended]);
        Ok(())
    }
    fn play(&mut self) -> Result<(), String> {
        self.status = PlaybackStatus::Playing;
        Ok(())
    }
    fn pause(&mut self) -> Result<(), String> {
        self.status = PlaybackStatus::Paused;
        Ok(())
    }
    fn resume(&mut self) -> Result<(), String> {
        self.status = PlaybackStatus::Playing;
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<PlaybackEventKind>, String> {
        Ok(self.events.pop_front())
    }
    fn status(&self) -> PlaybackStatus {
        self.status
    }
    fn close(&mut self) {
        self.status = PlaybackStatus::Empty;
        self.events.clear();
    }
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        for _ in 0..100 {
            let index = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "harbor-music-panel-check-{}-{index}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "create isolated music-panel directory failed: {error}"
                    ))
                }
            }
        }
        Err("could not allocate a unique music-panel test directory".into())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn write_silent_wav(path: &Path) -> std::io::Result<()> {
    write_silent_wav_for(path, 120)
}

pub(crate) fn write_silent_wav_for(path: &Path, duration_ms: u32) -> std::io::Result<()> {
    const RATE: u32 = 8_000;
    const CHANNELS: u16 = 1;
    const BITS: u16 = 16;
    let bytes = RATE * duration_ms / 1_000 * u32::from(CHANNELS) * u32::from(BITS / 8);
    let mut output = fs::File::create(path)?;
    output.write_all(b"RIFF")?;
    output.write_all(&(36 + bytes).to_le_bytes())?;
    output.write_all(b"WAVEfmt ")?;
    output.write_all(&16u32.to_le_bytes())?;
    output.write_all(&1u16.to_le_bytes())?;
    output.write_all(&CHANNELS.to_le_bytes())?;
    output.write_all(&RATE.to_le_bytes())?;
    output.write_all(&(RATE * u32::from(CHANNELS) * u32::from(BITS / 8)).to_le_bytes())?;
    output.write_all(&(CHANNELS * (BITS / 8)).to_le_bytes())?;
    output.write_all(&BITS.to_le_bytes())?;
    output.write_all(b"data")?;
    output.write_all(&bytes.to_le_bytes())?;
    output.write_all(&vec![0u8; bytes as usize])?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, sync::Mutex};

    struct FakeTransport {
        status: PlaybackStatus,
        events: VecDeque<PlaybackEventKind>,
        opened: Vec<PathBuf>,
        failures: HashSet<PathBuf>,
        calls: Vec<&'static str>,
        fail_play: bool,
        close_count: usize,
    }

    impl Default for FakeTransport {
        fn default() -> Self {
            Self {
                status: PlaybackStatus::Empty,
                events: VecDeque::new(),
                opened: Vec::new(),
                failures: HashSet::new(),
                calls: Vec::new(),
                fail_play: false,
                close_count: 0,
            }
        }
    }

    impl AudioTransport for FakeTransport {
        fn open(&mut self, path: &Path) -> Result<(), String> {
            self.calls.push("open");
            if self.failures.contains(path) {
                self.status = PlaybackStatus::Failed;
                return Err("synthetic decoder failure".into());
            }
            self.opened.push(path.to_path_buf());
            self.status = PlaybackStatus::Loading;
            self.events.push_back(PlaybackEventKind::Ready);
            Ok(())
        }
        fn play(&mut self) -> Result<(), String> {
            self.calls.push("play");
            if self.fail_play {
                self.status = PlaybackStatus::Failed;
                return Err("synthetic output-device failure".into());
            }
            self.status = PlaybackStatus::Playing;
            Ok(())
        }
        fn pause(&mut self) -> Result<(), String> {
            self.calls.push("pause");
            self.status = PlaybackStatus::Paused;
            Ok(())
        }
        fn resume(&mut self) -> Result<(), String> {
            self.calls.push("resume");
            self.status = PlaybackStatus::Playing;
            Ok(())
        }
        fn stop(&mut self) -> Result<(), String> {
            self.calls.push("stop");
            self.status = PlaybackStatus::Stopped;
            Ok(())
        }
        fn poll(&mut self) -> Result<Option<PlaybackEventKind>, String> {
            Ok(self.events.pop_front())
        }
        fn status(&self) -> PlaybackStatus {
            self.status
        }
        fn position_ms(&mut self) -> Option<u64> {
            self.calls.push("position_ms");
            matches!(
                self.status,
                PlaybackStatus::Playing | PlaybackStatus::Paused
            )
            .then_some(321)
        }
        fn close(&mut self) {
            self.calls.push("close");
            self.close_count += 1;
            self.status = PlaybackStatus::Empty;
            self.events.clear();
        }
    }

    static TEST_MUTEX: Mutex<()> = Mutex::new(());

    struct TestData(TempDir);

    impl TestData {
        fn new() -> Self {
            Self(TempDir::new().unwrap())
        }
        fn profile(&self) -> PathBuf {
            self.0
                 .0
                .join("LOCALAPPDATA")
                .join("HarborDesk")
                .join("Music")
        }
        fn wav(&self, folder: &str, name: &str) -> PathBuf {
            let path = self.0 .0.join("media").join(folder).join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            write_silent_wav(&path).unwrap();
            path
        }
        fn queue(&self, player: FakeTransport) -> MusicQueue<FakeTransport> {
            MusicQueue::open_in(self.profile(), player).unwrap()
        }
    }

    #[test]
    fn stable_play_request_survives_reordering_and_rejects_deleted_rows() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let mut panel = data.queue(FakeTransport::default());
        let mut studio = data.queue(FakeTransport::default());
        studio.add_files([data.wav("a", "one.wav"), data.wav("b", "two.wav")]).unwrap();
        let deleted = studio.tracks()[0].id().to_owned();
        let requested = studio.tracks()[1].id().to_owned();
        studio.select_index(0).unwrap();
        studio.remove_selected().unwrap();
        panel.play_by_id(&requested).unwrap();
        assert_eq!(panel.active_id(), Some(requested.as_str()));
        assert!(panel.play_by_id(&deleted).is_err());
        assert_eq!(panel.selected_id(), panel.active_id());
    }

    #[test]
    fn queue_selection_playback_pause_resume_and_idle_poll_contract() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "one.wav");
        let second = data.wav("b", "two.wav");
        let mut queue = data.queue(FakeTransport::default());
        queue.add_files([&first, &second]).unwrap();
        assert!(!queue.needs_poll());
        queue.select_index(1).unwrap();
        queue.play_selected().unwrap();
        assert!(queue.needs_poll());
        queue.poll_once().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Playing);
        assert_eq!(queue.active_id(), queue.selected_id());
        queue.toggle_pause().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Paused);
        assert!(!queue.needs_poll());
        queue.select_index(0).unwrap();
        queue.select_index(1).unwrap();
        assert_eq!(queue.status_text(), "已暂停：two.wav");
        queue.toggle_pause().unwrap();
        assert!(queue.needs_poll());
    }

    #[test]
    fn explicit_stop_keeps_active_track_queue_and_can_play_again() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "stop-keep.wav");
        let mut queue = data.queue(FakeTransport::default());
        queue.add_files([&first]).unwrap();
        queue.play_selected().unwrap();
        queue.poll_once().unwrap();
        let active = queue.active_id().unwrap().to_owned();
        queue.stop().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Stopped);
        assert!(!queue.needs_poll());
        assert_eq!(queue.active_id(), Some(active.as_str()));
        assert_eq!(queue.tracks().len(), 1);
        assert!(first.is_file());
        queue.toggle_pause().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Stopped);
        queue.play_selected().unwrap();
        assert!(queue.needs_poll());
        queue.poll_once().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Playing);
        assert_eq!(queue.active_id(), Some(active.as_str()));
        assert_eq!(queue.tracks().len(), 1);
    }

    #[test]
    fn navigation_and_natural_completion_follow_insertion_order_and_wrap() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "same.wav");
        let second = data.wav("b", "same.wav");
        let third = data.wav("c", "last.wav");
        let mut queue = data.queue(FakeTransport::default());
        queue.add_files([&first, &second, &third]).unwrap();
        let ids: Vec<_> = queue
            .tracks()
            .iter()
            .map(|track| track.id().to_owned())
            .collect();
        queue.play_selected().unwrap();
        queue.poll_once().unwrap();
        queue.player.events.push_back(PlaybackEventKind::Ended);
        queue.poll_once().unwrap();
        assert_eq!(queue.active_id(), Some(ids[1].as_str()));
        queue.previous().unwrap();
        assert_eq!(queue.active_id(), Some(ids[0].as_str()));
        queue.previous().unwrap();
        assert_eq!(queue.active_id(), Some(ids[2].as_str()));
        queue.next().unwrap();
        assert_eq!(queue.active_id(), Some(ids[0].as_str()));
        assert_ne!(
            display_track_title(&queue.tracks()[0], queue.tracks()),
            display_track_title(&queue.tracks()[1], queue.tracks())
        );
    }

    #[test]
    fn media_clock_sampling_preserves_events_and_same_track_replay_has_a_new_generation() {
        let data = TestData::new();
        let wav = data.wav("clock", "only.wav");
        let mut queue = data.queue(FakeTransport::default());
        queue.add_files([&wav]).unwrap();
        assert_eq!(queue.playback_generation(), 0);
        assert_eq!(queue.position_ms(), None);
        queue.play_selected().unwrap();
        let generation = queue.playback_generation();
        let active = queue.active_id().unwrap().to_owned();
        assert_ne!(generation, 0);
        assert_eq!(queue.position_ms(), None);
        assert_eq!(
            queue.player.events.len(),
            1,
            "sampling must not consume Ready"
        );
        queue.poll_once().unwrap();
        assert_eq!(queue.position_ms(), Some(321));
        queue.toggle_pause().unwrap();
        assert_eq!(queue.position_ms(), Some(321));
        assert!(!queue.needs_poll());
        queue.toggle_pause().unwrap();
        queue.player.events.push_back(PlaybackEventKind::Ended);
        assert_eq!(queue.position_ms(), Some(321));
        assert_eq!(
            queue.player.events.len(),
            1,
            "sampling must not consume Ended"
        );
        queue.poll_once().unwrap();
        assert_eq!(queue.active_id(), Some(active.as_str()));
        assert_ne!(queue.playback_generation(), generation);
        let automatic_generation = queue.playback_generation();
        queue.play_selected().unwrap();
        assert_ne!(queue.playback_generation(), automatic_generation);
        queue.close();
        assert_eq!(queue.position_ms(), None);
        assert!(!queue.needs_poll());
    }

    #[test]
    fn queue_removal_never_deletes_audio_and_refresh_keeps_stable_order() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "one.wav");
        let second = data.wav("b", "two.wav");
        let mut queue = data.queue(FakeTransport::default());
        queue.add_files([&first, &second]).unwrap();
        let original = fs::read(&first).unwrap();
        let first_id = queue.tracks()[0].id().to_owned();
        queue.refresh().unwrap();
        assert_eq!(queue.tracks()[0].id(), first_id);
        queue.remove_selected().unwrap();
        assert!(queue.tracks().iter().all(|track| track.id() != first_id));
        assert_eq!(fs::read(first).unwrap(), original);
        assert_eq!(queue.tracks()[0].path(), second.canonicalize().unwrap());
    }

    #[test]
    fn system_next_uses_the_playing_track_after_highlight_changes() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let mut queue = data.queue(FakeTransport::default());
        queue
            .add_files([
                data.wav("a", "1.wav"),
                data.wav("b", "2.wav"),
                data.wav("c", "3.wav"),
            ])
            .unwrap();
        let second = queue.tracks()[1].id().to_owned();
        queue.play_selected().unwrap();
        queue.poll_once().unwrap();
        queue.select_index(2).unwrap();
        queue.navigate_playing(true).unwrap();
        assert_eq!(queue.active_id(), Some(second.as_str()));
    }

    #[test]
    fn decode_failures_try_each_track_at_most_once_per_attempt_chain() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "bad-one.wav");
        let second = data.wav("b", "bad-two.wav");
        let third = data.wav("c", "good.wav");
        let mut player = FakeTransport::default();
        player.failures.extend([
            first.canonicalize().unwrap(),
            second.canonicalize().unwrap(),
        ]);
        let mut queue = data.queue(player);
        queue.add_files([&first, &second, &third]).unwrap();
        queue.play_selected().unwrap();
        assert_eq!(queue.active_id(), queue.tracks().get(2).map(Track::id));
        assert!(queue.needs_poll());
        queue.poll_once().unwrap();
        assert_eq!(queue.playback_status(), PlaybackStatus::Playing);
        let opened = &queue.player.opened;
        assert_eq!(opened, &[third.canonicalize().unwrap()]);
        assert!(
            queue.failed_ids.is_empty(),
            "successful playback clears the prior failure chain"
        );
    }

    #[test]
    fn all_failed_tracks_stop_after_one_bounded_pass() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "bad-one.wav");
        let second = data.wav("b", "bad-two.wav");
        let mut player = FakeTransport::default();
        player.failures.extend([
            first.canonicalize().unwrap(),
            second.canonicalize().unwrap(),
        ]);
        let mut queue = data.queue(player);
        queue.add_files([&first, &second]).unwrap();
        queue.play_selected().unwrap();
        assert_eq!(queue.failed_ids.len(), 2);
        assert!(!queue.needs_poll());
        assert_eq!(queue.playback_status(), PlaybackStatus::Empty);
        assert!(queue.status_text().contains("尝试完毕"));
    }

    #[test]
    fn two_ready_tracks_with_play_errors_stop_polling_and_close_transport() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let data = TestData::new();
        let first = data.wav("a", "ready-one.wav");
        let second = data.wav("b", "ready-two.wav");
        let mut player = FakeTransport::default();
        player.fail_play = true;
        let mut queue = data.queue(player);
        queue.add_files([&first, &second]).unwrap();

        queue.play_selected().unwrap();
        assert!(queue.needs_poll());
        queue.poll_once().unwrap(); // first Ready, play fails, try second
        assert_eq!(
            queue.player.opened,
            [
                first.canonicalize().unwrap(),
                second.canonicalize().unwrap()
            ]
        );
        assert_eq!(queue.active_id(), queue.tracks().get(1).map(Track::id));
        assert!(queue.needs_poll());

        queue.poll_once().unwrap(); // second Ready, play fails, bounded stop
        assert_eq!(
            queue
                .player
                .calls
                .iter()
                .filter(|call| **call == "play")
                .count(),
            2
        );
        assert!(!queue.needs_poll());
        assert_eq!(queue.playback_status(), PlaybackStatus::Empty);
        assert!(queue.active_id().is_none());
        assert_eq!(queue.failed_ids.len(), 2);
        assert!(queue.status_text().contains("尝试完毕"));
        assert!(queue.player.close_count >= 3);
    }

    #[test]
    fn explicit_wav_self_check_uses_isolated_localappdata_shaped_profile() {
        self_check().unwrap();
    }
}
