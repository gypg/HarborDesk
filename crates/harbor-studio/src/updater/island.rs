use super::{load_ui_prefs, runtime, Check, UpdaterRuntime};
use harbor_activity_island::update::{Card, Phase};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const CHANGED: u32 = WM_APP + 479;
static HOST: AtomicIsize = AtomicIsize::new(0);

pub fn attach(dock: isize) {
    HOST.store(dock, Ordering::Release);
    if dock != 0 {
        super::signal_ready();
    }
}

pub(super) fn attached() -> bool {
    HOST.load(Ordering::Acquire) != 0
}

pub(super) fn wake(automatic: bool) {
    let dock = HOST.load(Ordering::Acquire);
    if dock != 0 {
        unsafe { PostMessageW(dock, CHANGED, usize::from(automatic), 0) };
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Clear,
    RetryCheck,
    Show(Card),
}

impl UpdaterRuntime {
    fn notice(&self, automatic: bool, skipped: &str) -> Notice {
        let Some(release) = self.newer_release() else {
            return if automatic && !self.source_manual && self.status == "error" {
                Notice::RetryCheck
            } else {
                Notice::Clear
            };
        };
        let phase = match self.status.as_str() {
            "available" if automatic && !self.source_manual && release.version != skipped
                && (release.has_download() || release.can_resolve_package()) => Phase::Offer,
            "downloading" => Phase::Downloading {
                bytes: self.downloaded_bytes,
                total: self.total_bytes,
            },
            "verifying" => Phase::Verifying,
            "ready" if self.ready_package().is_some() => Phase::Ready,
            "error" | "ready" => Phase::Failed,
            _ => return Notice::Clear,
        };
        Notice::Show(Card { version: release.version.clone(), phase })
    }
}

pub fn current(automatic: bool) -> Notice {
    let skipped = if automatic { load_ui_prefs().skipped_version } else { String::new() };
    runtime().lock().unwrap_or_else(|error| error.into_inner()).notice(automatic, &skipped)
}

pub fn check(first: bool) {
    let request = if first { Check::Startup } else { Check::Retry };
    super::check_with(request, super::fetch_latest_github_release);
}

pub fn download(version: &str) -> Result<(), String> {
    super::download_with(Some(version), super::perform_download_and_stage).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{tests::test_release, StagedPackage};

    #[test]
    fn automatic_offer_requires_a_newer_unskipped_release_and_user_choice() {
        let mut state = UpdaterRuntime { current_version: "1.0.0".into(), ..Default::default() };
        assert!(state.can_check(Check::Startup));
        assert!(!state.can_check(Check::Retry));
        state.probe.running = true;
        assert!(!state.can_check(Check::Startup));
        state.probe.running = false;
        state.record_release(Some(test_release("1.0.0")));
        assert!(!state.can_check(Check::Startup));
        assert_eq!(state.notice(true, ""), Notice::Clear);
        state.record_release(Some(test_release("1.0.1")));
        assert_eq!(state.notice(true, "1.0.1"), Notice::Clear);
        assert_eq!(state.notice(false, ""), Notice::Clear);
        assert_eq!(state.notice(true, ""), Notice::Show(Card { version: "1.0.1".into(), phase: Phase::Offer }));
        assert!(state.cancel_flag.is_none() && state.staged.is_none());
        state.source_manual = true;
        assert_eq!(state.notice(true, ""), Notice::Clear);
        state.source_manual = false;
        state.record_release(None);
        state.status = "error".into();
        assert_eq!(state.notice(true, ""), Notice::RetryCheck);
        assert_eq!(state.notice(false, ""), Notice::Clear);
        assert!(state.can_check(Check::Retry));
        state.source_manual = true;
        assert!(!state.can_check(Check::Retry));
    }

    #[test]
    fn orbit_needs_a_verified_present_package_before_showing_restart() {
        let mut state = UpdaterRuntime { current_version: "1.0.0".into(), ..Default::default() };
        state.record_release(Some(test_release("1.0.1")));
        let show = |phase| Notice::Show(Card { version: "1.0.1".into(), phase });
        state.begin_transfer(100, 0);
        state.downloaded_bytes = 100;
        assert_eq!(state.notice(false, ""), show(Phase::Downloading { bytes: 100, total: 100 }));
        state.status = "verifying".into();
        assert_eq!(state.notice(false, ""), show(Phase::Verifying));
        state.status = "ready".into();
        assert_eq!(state.notice(false, ""), show(Phase::Failed));
        state.staged = Some(StagedPackage {
            executable: std::env::current_exe().unwrap(),
            archive: None,
            managed: false,
            package_sha256: String::new(),
            executable_sha256: String::new(),
        });
        assert_eq!(state.notice(false, ""), show(Phase::Ready));
        state.staged.as_mut().unwrap().executable = Default::default();
        assert_eq!(state.notice(false, ""), show(Phase::Failed));
        state.status = "installing".into();
        assert_eq!(state.notice(false, ""), Notice::Clear);
    }
}
