//! P5 图标收纳：指定本地目录、集合与原生宿主、可逆文件事务。
pub mod desktop;
#[cfg(windows)]
mod hosts;
mod model;
#[cfg(windows)]
mod native;
#[cfg(not(windows))]
#[path = "native_stub.rs"]
mod native;
#[cfg(windows)]
mod parity_qa;
mod qa;
mod scope;
mod session;
mod shortcut;
mod store;
pub mod view;

#[cfg(windows)]
pub use hosts::run as run_panel;
#[cfg(windows)]
pub use hosts::run_controlled;
pub use model::{
    Appearance, Bounds, Collection, CollectionRole, Item, ItemKind, Layout, Material, Mode,
    NewEntries, Snapshot, State, DEFAULT_COLLECTION_ID, MAX_COLLECTIONS, MAX_TITLE_LENGTH,
};
#[cfg(not(windows))]
pub use native::run as run_panel;
pub use native::run as run_legacy_panel;
#[cfg(windows)]
pub use parity_qa::{restart_read, restart_write, run as run_parity_qa};
pub use qa::{model_check, run as run_qa, QaReport};
pub use scope::ScopedRoot;
pub use session::Session;
pub use store::{LoadStatus, StoreError, STORE_FILE_NAME};
