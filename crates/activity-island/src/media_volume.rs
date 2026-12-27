//! Per-application WASAPI volume control for the active music player
//! (inspired by Melos `ApplicationVolumeService` & `MediaSourceProcessResolver`).

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VolumeAdjustOutcome {
    pub target_label: String,
    pub percent: u8,
    pub per_app: bool,
}

pub(crate) fn process_candidates_for_source(source_id: &str, platform: &str) -> Vec<&'static str> {
    let low = format!(
        "{} {}",
        source_id.to_ascii_lowercase(),
        platform.to_ascii_lowercase()
    );
    let mut out = Vec::new();
    const MAP: &[(&str, &[&str])] = &[
        ("cloudmusic", &["cloudmusic"]),
        ("netease", &["cloudmusic"]),
        ("网易云", &["cloudmusic"]),
        ("qqmusic", &["qqmusic"]),
        ("qq音乐", &["qqmusic"]),
        ("kugou", &["kugou", "kgmusic"]),
        ("kgmusic", &["kugou", "kgmusic"]),
        ("酷狗", &["kugou", "kgmusic"]),
        ("kwmusic", &["kwmusic", "kwbox"]),
        ("kuwo", &["kwmusic", "kwbox"]),
        ("酷我", &["kwmusic", "kwbox"]),
        ("soda", &["sodamusic", "soda", "luna"]),
        ("汽水", &["sodamusic", "soda", "luna"]),
        ("bodian", &["bodian", "bodianmusic"]),
        ("波点", &["bodian", "bodianmusic"]),
        ("lx-music", &["lx-music-desktop", "lxmusic"]),
        ("lxmusic", &["lx-music-desktop", "lxmusic"]),
        ("洛雪", &["lx-music-desktop", "lxmusic"]),
        ("spotify", &["spotify"]),
        ("applemusic", &["applemusic", "amplibraryagent"]),
        ("itunes", &["itunes"]),
        ("foobar", &["foobar2000"]),
        ("musicbee", &["musicbee"]),
        ("aimp", &["aimp"]),
        ("yesplay", &["yesplaymusic"]),
        ("salt", &["saltplayer", "salt"]),
        ("cider", &["cider"]),
        ("listen1", &["listen1"]),
        ("harbordock", &["harbordock"]),
    ];
    for &(needle, procs) in MAP {
        if low.contains(needle) {
            for &p in procs {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

pub(crate) fn step_volume_percent(current_scalar: f32, delta_steps: i32) -> (f32, u8) {
    let cur_pct = (current_scalar.clamp(0.0, 1.0) * 100.0).round() as i32;
    let next_pct = (cur_pct + delta_steps * 4).clamp(0, 100) as u8;
    (next_pct as f32 / 100.0, next_pct)
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator,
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
        use windows::Win32::Media::Audio::AudioSessionStateActive;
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
        let candidates = process_candidates_for_source(source_id, platform);
        let source_stem = source_id
            .rsplit(['\\', '/', '!'])
            .next()
            .unwrap_or("")
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_ascii_lowercase();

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

            if let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                if let Ok(list) = mgr.GetSessionEnumerator() {
                    let count = list.GetCount().unwrap_or(0);
                    let mut matched_pct: Option<u8> = None;
                    for idx in 0..count {
                        let Ok(ctrl) = list.GetSession(idx) else {
                            continue;
                        };
                        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                            continue;
                        };
                        let pid = ctrl2.GetProcessId().unwrap_or(0);
                        let Some(stem) = process_stem_for_pid(pid) else {
                            continue;
                        };
                        if stem.ends_with("_proxy") {
                            continue;
                        }
                        let is_match = candidates.iter().any(|&c| stem == c || stem.contains(c))
                            || (!source_stem.is_empty()
                                && source_stem.len() >= 4
                                && stem.contains(&source_stem));
                        if !is_match {
                            continue;
                        }
                        let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() else {
                            continue;
                        };
                        let cur = simple.GetMasterVolume().unwrap_or(1.0);
                        let (next_scalar, next_pct) = step_volume_percent(cur, delta_steps);
                        if simple.SetMasterVolume(next_scalar, std::ptr::null()).is_ok() {
                            if delta_steps > 0 {
                                let _ = simple.SetMute(false, std::ptr::null());
                            }
                            matched_pct = Some(next_pct);
                        }
                    }
                    if let Some(pct) = matched_pct {
                        let label = if platform.trim().is_empty() {
                            "播放器".to_string()
                        } else {
                            platform.trim().to_string()
                        };
                        return Some(VolumeAdjustOutcome {
                            target_label: label,
                            percent: pct,
                            per_app: true,
                        });
                    }
                }
            }

            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let cur = endpoint.GetMasterVolumeLevelScalar().ok()?;
            let (next_scalar, next_pct) = step_volume_percent(cur, delta_steps);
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
        assert!(process_candidates_for_source("cloudmusic.exe", "网易云音乐").contains(&"cloudmusic"));
        assert!(process_candidates_for_source("QQMusic.exe", "QQ音乐").contains(&"qqmusic"));
        assert!(process_candidates_for_source("SodaMusic.exe", "汽水音乐").contains(&"sodamusic"));
        assert!(process_candidates_for_source("SpotifyAB.SpotifyMusic", "Spotify").contains(&"spotify"));
    }

    #[test]
    fn steps_volume_cleanly_within_bounds() {
        assert_eq!(step_volume_percent(0.5, 1).1, 54);
        assert_eq!(step_volume_percent(0.5, -1).1, 46);
        assert_eq!(step_volume_percent(0.99, 2).1, 100);
        assert_eq!(step_volume_percent(0.02, -2).1, 0);
    }
}
