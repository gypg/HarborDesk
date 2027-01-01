//! Per-application WASAPI volume control for the active music player
//! (inspired by Melos `ApplicationVolumeService` & `MediaSourceProcessResolver`).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeAdjustOutcome {
    pub target_label: String,
    pub percent: u8,
    pub per_app: bool,
}

#[derive(Default)]
pub struct MediaWheel {
    target: u64,
    shift: bool,
    remainder: i32,
}

impl MediaWheel {
    pub fn steps(&mut self, target: u64, shift: bool, delta: i16) -> i32 {
        if (self.target, self.shift) != (target, shift) {
            self.target = target;
            self.shift = shift;
            self.remainder = 0;
        }
        self.remainder += i32::from(delta);
        let notches = self.remainder / 120;
        self.remainder %= 120;
        if shift { notches.signum() } else { notches.clamp(-4, 4) }
    }
}

fn source_stem(source_id: &str) -> String {
    let file = source_id.trim().rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    if stem.contains('!') {
        crate::player_program(stem).unwrap_or_default().to_owned()
    } else {
        stem.to_owned()
    }
}

fn aliases(stem: &str) -> &'static [&'static str] {
    match stem {
        "netease" | "netease.cloudmusic" | "neteasemusic" | "163music" | "music.163" | "网易云音乐" => &["cloudmusic"],
        "qq音乐" | "tencent.qqmusic" => &["qqmusic"],
        "kugou" | "kgmusic" | "酷狗音乐" => &["kugou", "kgmusic"],
        "kwmusic" | "kwbox" | "kuwo" | "酷我音乐" => &["kwmusic", "kwbox"],
        "sodamusic" | "soda" | "luna" | "汽水音乐" => &["sodamusic", "soda", "luna"],
        "bodian" | "bodianmusic" | "波点音乐" => &["bodian", "bodianmusic"],
        "lx-music" | "lxmusic" | "lx-music-desktop" | "洛雪音乐" => &["lx-music-desktop", "lxmusic"],
        "spotifyab.spotifymusic" => &["spotify"],
        "applemusic" => &["amplibraryagent"],
        "foobar" => &["foobar2000"],
        "yesplay" => &["yesplaymusic"],
        "salt" | "saltplayer" => &["saltplayer", "salt"],
        _ => &[],
    }
}

#[derive(Debug, PartialEq, Eq)]
enum VolumeTarget<Session> {
    System,
    Player(Session),
    Ambiguous,
}

fn volume_target<Session>(
    source_id: &str,
    sessions: impl IntoIterator<Item = (String, bool, Session)>,
) -> VolumeTarget<Session> {
    let source = source_stem(source_id);
    let alternatives = aliases(&source);
    let mut target = VolumeTarget::System;
    let mut best = None;
    for (stem, active, session) in sessions {
        if stem.is_empty() || stem.ends_with("_proxy") { continue; }
        let exact = stem == source;
        if !exact && !alternatives.contains(&stem.as_str()) { continue; }
        let rank = (active, exact);
        match best {
            Some(previous) if previous > rank => continue,
            Some(previous) if previous == rank => target = VolumeTarget::Ambiguous,
            _ => {
                best = Some(rank);
                target = VolumeTarget::Player(session);
            }
        }
    }
    target
}

fn step_volume_percent(current: Option<f32>, steps: i32) -> Option<(f32, u8)> {
    let level = current.filter(|value| (0.0..=1.0).contains(value))?;
    let percent = (level * 100.0).round() as i32;
    let next = (percent + steps.clamp(-25, 25) * 4).clamp(0, 100) as u8;
    Some((f32::from(next) / 100.0, next))
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired,
        IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    pub(crate) fn process_image(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let mut buf = vec![0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            if ok == 0 || size == 0 {
                return None;
            }
            Some(String::from_utf16_lossy(&buf[..size as usize]).to_ascii_lowercase())
        }
    }

    fn process_stem_for_pid(pid: u32) -> Option<String> {
        let path = process_image(pid)?;
        let name = path.rsplit(['\\', '/']).next()?;
        let stem = name.strip_suffix(".exe").unwrap_or(name);
        (!stem.is_empty()).then(|| stem.to_string())
    }

    pub(crate) fn active_cloudmusic() -> Option<(u32, String)> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?;
            let list = manager.GetSessionEnumerator().ok()?;
            let mut active = None;
            for index in 0..list.GetCount().ok()?.min(128) {
                let Ok(session) = list.GetSession(index) else { continue };
                if session.GetState().ok() != Some(AudioSessionStateActive) { continue; }
                let Ok(control) = session.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = control.GetProcessId() else { continue };
                let Some(image) = process_image(pid) else { continue };
                if image.ends_with("\\cloudmusic.exe") {
                    if active.as_ref().is_some_and(|(other, _)| *other != pid) { return None; }
                    active = Some((pid, image));
                }
            }
            active
        }
    }

    pub(crate) fn adjust_source_volume(
        source_id: &str,
        platform: &str,
        delta_steps: i32,
    ) -> Option<VolumeAdjustOutcome> {
        if delta_steps == 0 {
            return None;
        }
        unsafe {
            let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            struct Guard(bool);
            impl Drop for Guard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe { CoUninitialize() };
                    }
                }
            }
            let _g = Guard(com_ok);

            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()?;

            let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?;
            let list = manager.GetSessionEnumerator().ok()?;
            let mut sessions = Vec::new();
            let mut unresolved_active = false;
            for index in 0..list.GetCount().ok()? {
                let control = list.GetSession(index).ok()?.cast::<IAudioSessionControl2>().ok()?;
                let state = control.GetState().ok()?;
                if state == AudioSessionStateExpired { continue; }
                let pid = control.GetProcessId().ok()?;
                if pid == 0 { continue; }
                let Some(stem) = process_stem_for_pid(pid) else {
                    unresolved_active |= state == AudioSessionStateActive;
                    continue;
                };
                sessions.push((stem, state == AudioSessionStateActive, (state, control)));
            }
            match volume_target(source_id, sessions) {
                VolumeTarget::Ambiguous => return None,
                VolumeTarget::Player((state, control)) => {
                    let simple = control.cast::<ISimpleAudioVolume>().ok()?;
                    let (scalar, percent) = step_volume_percent(simple.GetMasterVolume().ok(), delta_steps)?;
                    if control.GetState().ok()? != state { return None; }
                    simple.SetMasterVolume(scalar, std::ptr::null()).ok()?;
                    if delta_steps > 0 {
                        let _ = simple.SetMute(false, std::ptr::null());
                    }
                    let label = platform.trim();
                    return Some(VolumeAdjustOutcome {
                        target_label: if label.is_empty() { "播放器" } else { label }.to_owned(),
                        percent,
                        per_app: true,
                    });
                }
                VolumeTarget::System if unresolved_active => return None,
                VolumeTarget::System => {}
            }

            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let (next_scalar, next_pct) = step_volume_percent(endpoint.GetMasterVolumeLevelScalar().ok(), delta_steps)?;
            endpoint
                .SetMasterVolumeLevelScalar(next_scalar, std::ptr::null())
                .ok()?;
            if delta_steps > 0 {
                let _ = endpoint.SetMute(false, std::ptr::null());
            }
            Some(VolumeAdjustOutcome {
                target_label: "系统音量".to_string(),
                percent: next_pct,
                per_app: false,
            })
        }
    }
}

#[cfg(windows)]
pub(crate) use native::{active_cloudmusic, process_image};

pub(crate) fn adjust_source_volume(
    source_id: &str,
    platform: &str,
    delta_steps: i32,
) -> Option<VolumeAdjustOutcome> {
    #[cfg(windows)]
    {
        native::adjust_source_volume(source_id, platform, delta_steps)
    }
    #[cfg(not(windows))]
    {
        let _ = (source_id, platform, delta_steps);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_chinese_and_desktop_music_sources_to_process_names() {
        for (source, stem) in [
            ("cloudmusic.exe", "cloudmusic"),
            ("网易云音乐", "cloudmusic"),
            ("QQMusic.exe", "qqmusic"),
            ("SodaMusic.exe", "sodamusic"),
            ("SpotifyAB.SpotifyMusic", "spotify"),
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "spotify"),
            ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "microsoft.media.player"),
        ] {
            assert_eq!(volume_target(source, [(stem.to_owned(), true, 1)]), VolumeTarget::Player(1));
        }
    }

    #[test]
    fn packaged_players_do_not_target_unrelated_app_or_music_executables() {
        assert_ne!(source_stem("Netease.CloudMusic_abc!App"), "app");
        assert_ne!(source_stem("Other.Reader_abc!Music"), "music");
        assert_eq!(source_stem("C:/apps/Player.ExE"), "player");
        let sessions = [("app".into(), true, 1), ("cloudmusic".into(), true, 2)];
        assert_eq!(volume_target("Netease.CloudMusic_abc!App", sessions), VolumeTarget::Player(2));
    }

    #[test]
    fn player_selection_ignores_parent_folder_and_loose_platform_substrings() {
        for (source, other) in [
            ("C:/Spotify/tools/Player.exe", "spotify"),
            ("MySaltLake.exe", "salt"),
            ("notcloudmusic.exe", "cloudmusic"),
            ("cloudmusic_proxy.exe", "cloudmusic_proxy"),
        ] {
            assert_eq!(volume_target(source, [(other.to_owned(), true, 1)]), VolumeTarget::System);
        }
    }

    #[test]
    fn prefers_a_single_active_session_before_a_paused_or_ambiguous_match() {
        let paused = ("cloudmusic".into(), false, 1);
        let playing = ("cloudmusic".into(), true, 2);
        let source = "CloudMusic.exe";
        assert_eq!(volume_target(source, [paused.clone()]), VolumeTarget::Player(1));
        assert_eq!(volume_target(source, [paused.clone(), playing.clone()]), VolumeTarget::Player(2));
        assert_eq!(volume_target(source, [playing.clone(), paused.clone()]), VolumeTarget::Player(2));
        assert_eq!(volume_target(source, [paused.clone(), paused.clone(), playing.clone()]), VolumeTarget::Player(2));
        assert_eq!(volume_target(source, [playing.clone(), playing, paused]), VolumeTarget::Ambiguous);
        let players = [("soda".into(), true, 3), ("luna".into(), true, 4), ("sodamusic".into(), true, 5)];
        assert_eq!(volume_target("sodamusic.exe", players), VolumeTarget::Player(5));
    }

    #[test]
    fn missing_or_invalid_player_levels_never_jump_to_full_volume() {
        assert_eq!(step_volume_percent(None, -1), None);
        assert_eq!(step_volume_percent(Some(f32::NAN), 1), None);
        assert_eq!(step_volume_percent(Some(1.1), -1), None);
    }

    #[test]
    fn wheel_sums_precision_deltas_without_carrying_between_tracks_or_modes() {
        let mut wheel = MediaWheel::default();
        assert_eq!(wheel.steps(10, false, 60), 0);
        assert_eq!(wheel.steps(10, false, 60), 1);
        assert_eq!(wheel.steps(10, false, -240), -2);
        assert_eq!(wheel.steps(10, false, -80), 0);
        assert_eq!(wheel.steps(10, true, -60), 0);
        assert_eq!(wheel.steps(11, true, -60), 0);
        assert_eq!(wheel.steps(11, true, -60), -1);
        assert_eq!(wheel.steps(11, true, 360), 1);
    }

    #[test]
    fn steps_volume_cleanly_within_bounds() {
        assert_eq!(step_volume_percent(Some(0.5), 1).unwrap().1, 54);
        assert_eq!(step_volume_percent(Some(0.5), -1).unwrap().1, 46);
        assert_eq!(step_volume_percent(Some(0.99), 2).unwrap().1, 100);
        assert_eq!(step_volume_percent(Some(0.02), -2).unwrap().1, 0);
        assert_eq!(step_volume_percent(Some(0.5), i32::MAX).unwrap().1, 100);
    }
}
