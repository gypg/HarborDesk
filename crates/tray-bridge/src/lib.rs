//! Read-only names from the classic Windows notification-area toolbar.
//! An absent/unknown provider isn't proof that there are no tray items.
// windows::core is the already locked core ABI used by the provider macro.
#[cfg(all(windows, any(test, feature = "d07-qa")))]
extern crate self as windows_core;
#[cfg(all(windows, any(test, feature = "d07-qa")))]
#[doc(hidden)]
pub use windows::core::{AsImpl, ComObject, ComObjectInner, ComObjectInterface,
    DYNAMIC_CAST_IID, GUID, HRESULT, IInspectable, IInspectable_Vtbl, imp, Interface,
    InterfaceRef, IUnknown, IUnknownImpl, StaticComObject};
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

/// 身份只在当前宿主生命周期内有效；名称和列表位置均不能替代它。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    host: usize,
    process: u32,
    runtime: Vec<i32>,
    name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayItem {
    pub name: String,
    pub identity: Option<Identity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation { Focus, ContextMenu }

#[cfg(windows)]
pub use win::native::{invoke_default, invoke_overflow_chevron, operate, read_items};
#[cfg(not(windows))]
pub fn invoke_overflow_chevron() -> bool {
    false
}
#[cfg(all(windows, any(test, feature = "d07-qa")))]
#[doc(hidden)]
pub use win::native_qa::{native_self_check, with_owned_items};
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
