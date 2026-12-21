//! Active audio session classification for music-only spectrum gating.
//! Keeps video apps, browsers, chat apps, and system notification sounds from
//! triggering the spectrum when music gating is enabled.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceClass {
    Music,
    Video,
    SystemOrChat,
    Browser,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateDecision {
    Pass,
    Blocked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveSession {
    pub is_system_sounds: bool,
    pub process_name: String,
}

const MUSIC_EXACT: &[&str] = &[
    "lx-music",
    "lxmusic",
    "lx-music-desktop",
    "cloudmusic",
    "qqmusic",
    "kugou",
    "kgmusic",
    "kwmusic",
    "kwbox",
    "kuwo",
    "sodamusic",
    "soda",
    "luna",
    "spotify",
    "applemusic",
    "foobar2000",
    "musicbee",
    "aimp",
    "winamp",
    "itunes",
    "harbordock",
    "harbordesk",
    "folia",
    "izuna",
    "yesplaymusic",
    "listen1",
    "cider",
    "tidal",
    "deezer",
    "qobuz",
    "feishin",
    "audacious",
    "strawberry",
    "wmplayer",
    "music.ui",
    "microsoft.zunemusic",
    "groove",
    "zune",
    "saltplayer",
    "dopamine",
    "roon",
    "hqplayer",
    "audirvana",
];

const MUSIC_PREFIXES: &[&str] = &[
    "lx-music",
    "lxmusic",
    "cloudmusic",
    "qqmusic",
    "kgmusic",
    "kugou",
    "kwmusic",
    "kuwo",
    "sodamusic",
    "harbordock",
    "harbordesk",
    "folia",
    "foobar",
    "yesplaymusic",
];

const VIDEO_KEYS: &[&str] = &[
    "potplayer",
    "potplayermini",
    "potplayermini64",
    "mpv",
    "vlc",
    "mpc-hc",
    "mpc-hc64",
    "mpc-be",
    "mpc-be64",
    "iqiyi",
    "qyplayer",
    "qyclientsdk",
    "youku",
    "bilibili",
    "douyin",
    "tenvideo",
    "qqlive",
    "mgtv",
    "tudou",
    "kodi",
    "plex",
    "jellyfin",
    "obs64",
    "obs32",
    "jianyingpro",
    "capcut",
];

const SYSTEM_OR_CHAT_EXACT: &[&str] = &[
    "explorer",
    "system",
    "audiodg",
    "shellexperiencehost",
    "searchhost",
    "searchapp",
    "startmenuexperiencehost",
    "runtimebroker",
    "wechat",
    "weixin",
    "wechatappex",
    "qq",
    "qqnt",
    "tim",
    "dingtalk",
    "feishu",
    "lark",
    "teams",
    "ms-teams",
    "slack",
    "discord",
    "telegram",
    "zoom",
    "wemeet",
    "wemeetapp",
    "tencentmeeting",
    "skype",
    "whatsapp",
    "koko",
    "yy",
];

const BROWSER_KEYS: &[&str] = &[
    "msedge",
    "chrome",
    "firefox",
    "opera",
    "brave",
    "vivaldi",
    "qqbrowser",
    "360se",
    "360chrome",
    "360chromex",
    "sogouexplorer",
    "iexplore",
    "maxthon",
    "thorium",
    "lbbrowser",
    "2345explorer",
    "arc",
    "waterfox",
    "floorp",
    "zen",
];

pub fn normalize_process_stem(path_or_name: &str) -> String {
    let trimmed = path_or_name.trim().trim_matches('"');
    let file_name = trimmed
        .rsplit(|ch| ch == '\\' || ch == '/')
        .next()
        .unwrap_or(trimmed);
    let lower = file_name.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

pub fn classify_process(path_or_name: &str) -> SourceClass {
    let stem = normalize_process_stem(path_or_name);
    if stem.is_empty() {
        return SourceClass::Other;
    }
    if MUSIC_EXACT.contains(&stem.as_str())
        || MUSIC_PREFIXES.iter().any(|prefix| stem.starts_with(prefix))
    {
        return SourceClass::Music;
    }
    if SYSTEM_OR_CHAT_EXACT.contains(&stem.as_str()) {
        return SourceClass::SystemOrChat;
    }
    if VIDEO_KEYS
        .iter()
        .any(|key| stem == *key || stem.starts_with(key))
    {
        return SourceClass::Video;
    }
    if BROWSER_KEYS
        .iter()
        .any(|key| stem == *key || stem.starts_with(key))
    {
        return SourceClass::Browser;
    }
    SourceClass::Other
}

pub fn evaluate_active_sessions(sessions: &[ActiveSession]) -> GateDecision {
    if sessions.is_empty() {
        return GateDecision::Pass;
    }
    let mut has_music = false;
    let mut has_blocked = false;
    let mut has_other = false;
    for session in sessions {
        if session.is_system_sounds {
            has_blocked = true;
            continue;
        }
        match classify_process(&session.process_name) {
            SourceClass::Music => has_music = true,
            SourceClass::Video | SourceClass::SystemOrChat | SourceClass::Browser => {
                has_blocked = true;
            }
            SourceClass::Other => has_other = true,
        }
    }
    if has_music {
        GateDecision::Pass
    } else if has_blocked && !has_other {
        GateDecision::Blocked
    } else {
        GateDecision::Pass
    }
}

#[cfg(windows)]
fn process_image_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, MAX_PATH},
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    if pid == 0 {
        return Some("system".to_owned());
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle == 0 {
        return None;
    }
    let mut buffer = [0u16; MAX_PATH as usize * 2];
    let mut len = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..len as usize]))
}

#[cfg(windows)]
pub(crate) fn probe_active_sessions(
    manager: &windows::Win32::Media::Audio::IAudioSessionManager2,
) -> Option<GateDecision> {
    use windows::{
        core::Interface,
        Win32::{
            Foundation::S_OK,
            Media::Audio::{AudioSessionStateActive, IAudioSessionControl2},
        },
    };
    let enumerator = unsafe { manager.GetSessionEnumerator() }.ok()?;
    let count = unsafe { enumerator.GetCount() }.ok()?.clamp(0, 128);
    let mut active = Vec::new();
    for index in 0..count {
        let Ok(control) = (unsafe { enumerator.GetSession(index) }) else {
            continue;
        };
        let Ok(state) = (unsafe { control.GetState() }) else {
            continue;
        };
        if state != AudioSessionStateActive {
            continue;
        }
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let is_system_sounds = unsafe { control2.IsSystemSoundsSession() } == S_OK;
        let process_name = if is_system_sounds {
            "system".to_owned()
        } else {
            let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
            process_image_name(pid).unwrap_or_default()
        };
        active.push(ActiveSession {
            is_system_sounds,
            process_name,
        });
    }
    Some(evaluate_active_sessions(&active))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_full_paths_and_case() {
        assert_eq!(
            normalize_process_stem(r"C:\Program Files\LX Music\lx-music-desktop.EXE"),
            "lx-music-desktop"
        );
        assert_eq!(
            normalize_process_stem("PotPlayerMini64.exe"),
            "potplayermini64"
        );
        assert_eq!(
            normalize_process_stem("  \"CloudMusic.exe\" "),
            "cloudmusic"
        );
    }

    #[test]
    fn classifies_music_video_browser_and_chat_sources() {
        assert_eq!(classify_process("lx-music-desktop.exe"), SourceClass::Music);
        assert_eq!(classify_process("LXMusic.exe"), SourceClass::Music);
        assert_eq!(classify_process("cloudmusic.exe"), SourceClass::Music);
        assert_eq!(classify_process("QQMusic.exe"), SourceClass::Music);
        assert_eq!(classify_process("HarborDock.exe"), SourceClass::Music);
        assert_eq!(classify_process("Folia.exe"), SourceClass::Music);
        assert_eq!(classify_process("Spotify.exe"), SourceClass::Music);
        assert_eq!(classify_process("foobar2000.exe"), SourceClass::Music);

        assert_eq!(classify_process("PotPlayerMini64.exe"), SourceClass::Video);
        assert_eq!(classify_process("vlc.exe"), SourceClass::Video);
        assert_eq!(classify_process("mpv.exe"), SourceClass::Video);
        assert_eq!(classify_process("bilibili.exe"), SourceClass::Video);
        assert_eq!(classify_process("douyin.exe"), SourceClass::Video);

        assert_eq!(classify_process("WeChat.exe"), SourceClass::SystemOrChat);
        assert_eq!(classify_process("QQ.exe"), SourceClass::SystemOrChat);
        assert_eq!(classify_process("explorer.exe"), SourceClass::SystemOrChat);
        assert_eq!(classify_process("ms-teams.exe"), SourceClass::SystemOrChat);

        assert_eq!(classify_process("msedge.exe"), SourceClass::Browser);
        assert_eq!(classify_process("chrome.exe"), SourceClass::Browser);

        assert_eq!(
            classify_process("custom-dac-player.exe"),
            SourceClass::Other
        );
    }

    #[test]
    fn gate_blocks_video_chat_system_and_passes_music() {
        let video_only = [ActiveSession {
            is_system_sounds: false,
            process_name: r"C:\Apps\PotPlayerMini64.exe".into(),
        }];
        assert_eq!(evaluate_active_sessions(&video_only), GateDecision::Blocked);

        let system_only = [ActiveSession {
            is_system_sounds: true,
            process_name: String::new(),
        }];
        assert_eq!(
            evaluate_active_sessions(&system_only),
            GateDecision::Blocked
        );

        let chat_and_browser = [
            ActiveSession {
                is_system_sounds: false,
                process_name: "WeChat.exe".into(),
            },
            ActiveSession {
                is_system_sounds: false,
                process_name: "msedge.exe".into(),
            },
        ];
        assert_eq!(
            evaluate_active_sessions(&chat_and_browser),
            GateDecision::Blocked
        );

        let music_with_chat = [
            ActiveSession {
                is_system_sounds: false,
                process_name: "WeChat.exe".into(),
            },
            ActiveSession {
                is_system_sounds: false,
                process_name: "lx-music-desktop.exe".into(),
            },
        ];
        assert_eq!(
            evaluate_active_sessions(&music_with_chat),
            GateDecision::Pass
        );

        assert_eq!(evaluate_active_sessions(&[]), GateDecision::Pass);
    }
}
