//! P5 图标收纳：指定本地目录、集合与原生宿主、可逆文件事务。
mod model;
#[cfg(windows)]
mod native;
#[cfg(not(windows))]
#[path = "native_stub.rs"]
mod native;
mod qa;
mod scope;
mod session;
mod shortcut;
mod store;

pub use model::{
    Bounds, Collection, CollectionRole, Item, ItemKind, Layout, Mode, Snapshot, State,
    DEFAULT_COLLECTION_ID, MAX_COLLECTIONS, MAX_TITLE_LENGTH,
};
pub use native::run as run_panel;
pub use qa::{model_check, run as run_qa, QaReport};
pub use scope::ScopedRoot;
pub use session::Session;
pub use store::{LoadStatus, StoreError, STORE_FILE_NAME};
