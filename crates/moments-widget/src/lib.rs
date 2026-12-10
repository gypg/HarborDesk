//! Native Win32 presentation window for HarborDesk Moments.
//!
//! The window owns only explicit local-file selection, list presentation,
//! playback notifications and user interaction. Storage and decoding are
//! delegated to the moments-library and moments-playback crates.

#[cfg(windows)]
mod handoff;
#[cfg(windows)]
mod win32;

/// Stable native child-control IDs for UI automation and accessibility checks.
pub mod control_ids {
    pub const ADD_FILES: u32 = 5601;
    pub const PREVIOUS: u32 = 5602;
    pub const NEXT: u32 = 5603;
    pub const PLAY_PAUSE: u32 = 5604;
    pub const REMOVE: u32 = 5605;
    pub const MEDIA_LIST: u32 = 5606;
    pub const STATUS: u32 = 5607;
}

/// Show the user's profile-local Moments window.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run()
    }
    #[cfg(not(windows))]
    {
        Err("harbor-moments-widget requires a Windows native window".into())
    }
}

/// Show the profile-local window and import the caller's explicit local paths.
pub fn run_with_files(files: &[std::path::PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_with_files(files)
    }
    #[cfg(not(windows))]
    {
        let _ = files;
        Err("harbor-moments-widget requires a Windows native window".into())
    }
}

/// Check API-level behavior and hidden native controls without opening or
/// modifying the user's profile or media files.
pub fn self_check() -> Result<(), String> {
    if control_ids::ADD_FILES != 5601
        || control_ids::PREVIOUS != 5602
        || control_ids::NEXT != 5603
        || control_ids::PLAY_PAUSE != 5604
        || control_ids::REMOVE != 5605
        || control_ids::MEDIA_LIST != 5606
        || control_ids::STATUS != 5607
    {
        return Err("Moments public control IDs changed unexpectedly".into());
    }
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn public_control_ids_are_stable_and_contiguous() {
        assert_eq!(
            [
                crate::control_ids::ADD_FILES,
                crate::control_ids::PREVIOUS,
                crate::control_ids::NEXT,
                crate::control_ids::PLAY_PAUSE,
                crate::control_ids::REMOVE,
                crate::control_ids::MEDIA_LIST,
                crate::control_ids::STATUS,
            ],
            [5601, 5602, 5603, 5604, 5605, 5606, 5607]
        );
        crate::self_check().unwrap();
    }
}
