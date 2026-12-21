use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

/// Explicit absolute profile identity. Constructing it does not create or
/// modify a directory. Kernel objects use its SHA-256, never its private path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    key: String,
}

impl Profile {
    pub fn open_in(directory: impl AsRef<Path>) -> Result<Self, String> {
        let directory = directory.as_ref();
        if !directory.is_absolute()
            || directory
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err("profile 必须是无上级跳转的绝对本地目录".into());
        }
        let resolved = match directory.canonicalize() {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => directory.to_path_buf(),
            Err(_) => return Err("无法解析指定 profile".into()),
        };
        let text = resolved.to_str().ok_or("profile 需要有效的 Unicode 路径")?;
        #[cfg(windows)]
        let text = {
            let plain = text.strip_prefix(r"\\?\").unwrap_or(text);
            if plain.starts_with(r"\\") || !plain.as_bytes().get(1).is_some_and(|b| *b == b':') {
                return Err("profile 必须是绝对本地目录".into());
            }
            plain
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase()
        };
        #[cfg(not(windows))]
        let text = text.to_owned();
        Ok(Self {
            key: format!("{:x}", Sha256::digest(text.as_bytes())),
        })
    }

    pub fn default_profile() -> Result<Self, String> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA 未设置")?;
        Self::open_in(
            harbor_app_preferences::resolve_data_root(&PathBuf::from(base)).join("ActivityIsland"),
        )
    }

    pub fn key(&self) -> &str {
        &self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_stable_separate_and_read_only() {
        let base =
            std::env::temp_dir().join(format!("harbor-island-profile-{}", std::process::id()));
        assert!(!base.exists());
        let a = Profile::open_in(base.join("a")).unwrap();
        assert_eq!(a, Profile::open_in(base.join("a")).unwrap());
        assert_ne!(a, Profile::open_in(base.join("b")).unwrap());
        assert!(!base.exists());
        assert_eq!(a.key().len(), 64);
        assert!(Profile::open_in("relative").is_err());
        assert!(Profile::open_in(base.join("..").join("escape")).is_err());
    }
}
