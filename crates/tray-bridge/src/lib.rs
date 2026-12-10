//! Read-only names from the classic Windows notification-area toolbar.
//! An absent/unknown provider isn't proof that there are no tray items.
#[cfg(windows)]
mod win;

/// Missing shell support and a failing read are distinct from a successful empty toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayIssue {
    Unavailable(String),
    Failed(String),
}
impl std::fmt::Display for TrayIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(e) | Self::Failed(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for TrayIssue {}
#[cfg(windows)]
pub use win::{read_names, self_check};
pub fn list() -> Result<Vec<String>, String> {
    read_names().map_err(|e| e.to_string())
}
#[cfg(not(windows))]
pub fn read_names() -> Result<Vec<String>, TrayIssue> {
    Err(TrayIssue::Unavailable("需要 Windows 通知区域".into()))
}
#[cfg(not(windows))]
pub fn self_check() -> Result<(), String> {
    Ok(())
}
