use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Error {
    InvalidConfig,
    FutureVersion,
    InvalidCommand,
    InvalidName,
    InvalidAvatar,
    AvatarTooLarge,
    CallbackInvalid,
    CallbackInactive,
    CallbackState,
    CallbackExpired,
    AuthorizationDenied,
    InvalidToken,
    TokenExpired,
    NetworkUnavailable,
    ServiceUnavailable,
    InvalidResponse,
    StorageFailed,
    CredentialCorrupt,
    Cancelled,
    AuthRequired,
    DeviceInactive,
    BrowserFailed,
    LocalLogout,
    InvalidTarget,
    AvatarUploadFailed,
    WallpaperDownloadQuota,
    ConcurrentChange,
}
pub type Result<T> = std::result::Result<T, Error>;
impl Error {
    pub fn code(self) -> String {
        serde_json::to_value(self)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }
    pub fn transient(self) -> bool {
        matches!(self, Self::NetworkUnavailable | Self::ServiceUnavailable)
    }
    pub fn invalidates_identity(self) -> bool {
        matches!(
            self,
            Self::InvalidToken
                | Self::TokenExpired
                | Self::AuthRequired
                | Self::DeviceInactive
                | Self::CredentialCorrupt
        )
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.code())
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::StorageFailed
    }
}
