//! Native clock catalogs, independently versioned appearance, sixteen instances and countdown.
//! Lume retains twelve profile slots, including the two retired selectors;
//! GlassBoard retains thirteen visual styles. Timer rules keep the S36 wire behavior.
//! `self_check` operates only on hidden HWNDs and isolated in-memory state.

pub mod appearance;
pub mod config;
pub mod format;
pub mod instances;
mod persistence;
pub mod rules;
pub mod scene;
mod store;
#[cfg(test)]
mod test_support;

#[cfg(windows)]
mod win32;

pub use rules::{Phase, TimerState};

/// Runs the visible widget on the calling thread until its window closes.
pub fn run() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::run(config::Config::from_env())
    }
    #[cfg(not(windows))]
    {
        Err("harbor-clock-widget 仅提供 Windows 原生窗口实现".to_owned())
    }
}

/// Restores only enabled, non-closed identities from the current sixteen-slot
/// registry. Unlike explicit `run`, this never calls `Registry::launch`.
pub fn run_restored() -> Result<(), String> {
    #[cfg(windows)]
    { win32::run_restored(config::Config::from_env()) }
    #[cfg(not(windows))]
    { Err("时钟实例恢复需要 Windows".into()) }
}

/// Headless verification: pure rules with synthetic UTC, then a hidden native
/// window whose real controls are driven through start/pause/resume/reset/close.
/// Nothing is displayed.
pub fn self_check() -> Result<(), String> {
    rules::self_check()?;
    format::self_check()?;
    #[cfg(windows)]
    {
        win32::self_check()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Hidden native fixture for two-process close/restart QA in an explicit private directory.
pub fn self_check_restart(dir: &std::path::Path, restore: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::restart_check(dir, restore)
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, restore);
        Err("重启自检需要 Windows".into())
    }
}
