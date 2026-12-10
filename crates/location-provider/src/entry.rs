//! Pure validation of the click entry point.
//!
//! `RequestAccessAsync` may present UI, so the call has to be made by the
//! thread that owns the visible foreground window. This module decides that
//! from plain values so the rule can be tested with fakes; it performs no
//! Win32 call itself.

use crate::error::Error;

/// What the entry check needs to observe. All handles are opaque `usize`
/// values so tests do not depend on Win32 types.
pub(crate) trait EntryProbe {
    fn is_window(&self, window: usize) -> bool;
    fn is_visible(&self, window: usize) -> bool;
    fn window_thread(&self, window: usize) -> u32;
    fn window_process(&self, window: usize) -> u32;
    fn current_thread(&self) -> u32;
    fn current_process(&self) -> u32;
    fn root(&self, window: usize) -> usize;
    fn foreground_root(&self) -> usize;
}

/// Accepts only the visible foreground top-level window of this process, on
/// the calling thread. A hidden window is rejected even if it is on the right
/// thread: Windows will not treat it as a foreground consent owner, and
/// accepting it would recreate the background-STA bug behind a passing check.
pub(crate) fn validate_entry(window: usize, probe: &dyn EntryProbe) -> Result<(), Error> {
    if window == 0 || !probe.is_window(window) {
        return Err(Error::UiThreadRequired);
    }
    if !probe.is_visible(window) {
        return Err(Error::Platform("位置入口必须是可见的前台窗口".to_owned()));
    }
    if probe.window_process(window) != probe.current_process() {
        return Err(Error::UiThreadRequired);
    }
    let window_thread = probe.window_thread(window);
    if window_thread == 0 || window_thread != probe.current_thread() {
        return Err(Error::UiThreadRequired);
    }
    let foreground = probe.foreground_root();
    if foreground == 0 || foreground != probe.root(window) {
        return Err(Error::UiThreadRequired);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default, Clone)]
    struct Fake {
        window: usize,
        visible: bool,
        thread: u32,
        process: u32,
        current_thread: u32,
        current_process: u32,
        root: usize,
        foreground: usize,
    }

    impl Fake {
        fn good() -> Self {
            Self {
                window: 0x100,
                visible: true,
                thread: 7,
                process: 42,
                current_thread: 7,
                current_process: 42,
                root: 0x200,
                foreground: 0x200,
            }
        }
    }

    impl EntryProbe for Fake {
        fn is_window(&self, window: usize) -> bool {
            window == self.window
        }
        fn is_visible(&self, window: usize) -> bool {
            self.is_window(window) && self.visible
        }
        fn window_thread(&self, window: usize) -> u32 {
            if self.is_window(window) {
                self.thread
            } else {
                0
            }
        }
        fn window_process(&self, window: usize) -> u32 {
            if self.is_window(window) {
                self.process
            } else {
                0
            }
        }
        fn current_thread(&self) -> u32 {
            self.current_thread
        }
        fn current_process(&self) -> u32 {
            self.current_process
        }
        fn root(&self, window: usize) -> usize {
            if self.is_window(window) {
                self.root
            } else {
                0
            }
        }
        fn foreground_root(&self) -> usize {
            self.foreground
        }
    }

    #[test]
    fn foreground_visible_owner_thread_is_accepted() {
        assert_eq!(validate_entry(0x100, &Fake::good()), Ok(()));
    }

    #[test]
    fn background_thread_is_rejected_before_any_winrt_call() {
        let mut fake = Fake::good();
        fake.current_thread = 8;
        assert_eq!(validate_entry(0x100, &fake), Err(Error::UiThreadRequired));
    }

    #[test]
    fn foreign_process_window_is_rejected() {
        let mut fake = Fake::good();
        fake.current_process = 43;
        assert_eq!(validate_entry(0x100, &fake), Err(Error::UiThreadRequired));
    }

    #[test]
    fn hidden_window_is_rejected() {
        let mut fake = Fake::good();
        fake.visible = false;
        assert!(matches!(
            validate_entry(0x100, &fake),
            Err(Error::Platform(_))
        ));
    }

    #[test]
    fn non_foreground_window_is_rejected() {
        let mut fake = Fake::good();
        fake.foreground = 0x300;
        assert_eq!(validate_entry(0x100, &fake), Err(Error::UiThreadRequired));
        fake.foreground = 0;
        assert_eq!(validate_entry(0x100, &fake), Err(Error::UiThreadRequired));
    }

    #[test]
    fn null_or_destroyed_window_is_rejected() {
        assert_eq!(
            validate_entry(0, &Fake::good()),
            Err(Error::UiThreadRequired)
        );
        assert_eq!(
            validate_entry(0x999, &Fake::good()),
            Err(Error::UiThreadRequired)
        );
    }

    #[test]
    fn modal_child_shares_the_root_and_is_accepted() {
        // Only the root is compared, so a child control handle is fine as
        // long as it belongs to the same foreground top-level window.
        let mut fake = Fake::good();
        fake.window = 0x101;
        fake.visible = true;
        fake.thread = 7;
        fake.process = 42;
        fake.foreground = 0x200;
        assert_eq!(validate_entry(0x101, &fake), Ok(()));
    }
}
