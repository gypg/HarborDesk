//! Native Chinese-language UI for HarborDesk's explicitly selected local
//! music queue. Queue persistence and audio decoding remain in their own crates.

mod lyrics;
mod queue;
#[cfg(windows)]
mod smtc;

#[cfg(all(windows, test))]
mod test_thread;
#[cfg(windows)]
mod win32;

pub use queue::{AudioTransport, MusicQueue};
#[cfg(windows)]
pub use win32::{choose_files, play_from_studio};

/// Stable native class name for Dock activation and external UI regression.
pub const WINDOW_CLASS: &str = "HarborDesk.MusicPanel.v1";

/// Stable native control IDs for automation and accessibility checks.
pub mod control_ids {
    pub const QUEUE: u32 = 5801;
    pub const REFRESH: u32 = 5802;
    pub const ADD_FILES: u32 = 5803;
    pub const REMOVE: u32 = 5804;
    pub const PLAY: u32 = 5805;
    pub const PAUSE_RESUME: u32 = 5806;
    pub const PREVIOUS: u32 = 5807;
    pub const NEXT: u32 = 5808;
    pub const STATUS: u32 = 5809;
    pub const NOW_PLAYING: u32 = 5810;
    pub const QUEUE_LABEL: u32 = 5811;
    pub const NOW_PLAYING_LABEL: u32 = 5812;
    pub const DESKTOP_LYRICS: u32 = 5813;
    pub const STOP: u32 = 5814;
}

/// Open the profile-local queue in a native Win32 window.
///
/// The function runs the window's message loop until the user closes it.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-music-panel requires a Windows native window".into())
    }
}

/// Validate stable UI identifiers, the isolated queue model, and on Windows
/// the native silent-WAV playback lifecycle. All queue files are placed below
/// a unique temporary LOCALAPPDATA-shaped directory.
pub fn self_check() -> Result<(), String> {
    check_public_ids()?;
    queue::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

fn check_public_ids() -> Result<(), String> {
    let ids = [
        control_ids::QUEUE,
        control_ids::REFRESH,
        control_ids::ADD_FILES,
        control_ids::REMOVE,
        control_ids::PLAY,
        control_ids::PAUSE_RESUME,
        control_ids::PREVIOUS,
        control_ids::NEXT,
        control_ids::STATUS,
        control_ids::NOW_PLAYING,
        control_ids::QUEUE_LABEL,
        control_ids::NOW_PLAYING_LABEL,
        control_ids::DESKTOP_LYRICS,
        control_ids::STOP,
    ];
    if ids
        != [
            5801, 5802, 5803, 5804, 5805, 5806, 5807, 5808, 5809, 5810, 5811, 5812, 5813, 5814,
        ]
    {
        return Err("Music Panel public control IDs changed unexpectedly".into());
    }
    if WINDOW_CLASS != "HarborDesk.MusicPanel.v1" {
        return Err("Music Panel native class name changed unexpectedly".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn public_window_contract_and_isolated_queue_self_check() {
        #[cfg(windows)]
        crate::test_thread::prepare_registered().unwrap();
        super::self_check().unwrap();
    }
}

/// Independent media batch entry with an explicit profile and provider config.
pub fn run_media47(
    profile: &std::path::Path,
    config: &std::path::Path,
    visible: bool,
    report: Option<&std::path::Path>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_media47(profile, config, visible, report)
    }
    #[cfg(not(windows))]
    {
        let _ = (profile, config, visible, report);
        Err("Windows native music panel required".into())
    }
}

/// Music50 entry: version 1 config remains prefetch; version 2 offers native providers and HTTP ranges.
pub fn run_music50(profile:&std::path::Path,config:&std::path::Path,visible:bool,report:Option<&std::path::Path>)->Result<(),String>{run_media47(profile,config,visible,report)}

pub fn run_music50_visual(profile:&std::path::Path,config:&std::path::Path,visual:Option<&std::path::Path>,visible:bool,report:Option<&std::path::Path>)->Result<(),String>{
    #[cfg(windows)]{win32::configure_visual(visual,profile)?;}
    #[cfg(not(windows))]let _=visual;
    run_music50(profile,config,visible,report)
}
