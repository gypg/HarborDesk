//! Standalone native editor for first-level subtasks.

pub mod control_ids;
#[cfg(windows)]
mod keyboard;
mod model;

#[cfg(windows)]
mod win32;

/// Opens the profile-local subtask editor for one saved parent task.
pub fn run_for(parent_id: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run_for(parent_id)
    }
    #[cfg(not(windows))]
    {
        let _ = parent_id;
        Err("harbor-subtasks-widget 需要 Windows 原生窗口环境".to_owned())
    }
}

/// Runs deterministic model checks and hidden native-control checks.
/// The self-check uses a temporary profile and never acquires the normal
/// per-profile instance lock.
pub fn self_check() -> Result<(), String> {
    model::self_check()?;
    #[cfg(windows)]
    win32::self_check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn control_ids_are_stable_and_unique() {
        let mut ids = HashSet::new();
        for id in control_ids::ALL {
            assert!(ids.insert(id));
        }
        assert_eq!(control_ids::LIST, 0x5601);
        assert_eq!(control_ids::RELOAD, 0x5609);
    }

    #[test]
    fn local_self_check_is_runnable_without_windows() {
        self_check().unwrap();
    }
}
