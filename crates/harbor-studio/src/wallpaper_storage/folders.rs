use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) const LIBRARY: &str = "HarborDock-壁纸库";
pub(crate) const CATEGORIES: [&str; 7] = [
    "动漫二次元", "科幻赛博朋克", "游戏", "自然风景", "汽车", "科技抽象", "其他",
];

pub(super) fn library_path(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("请选择绝对路径目录".into());
    }
    let mut resolved = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) if name.to_string_lossy().ends_with(['.', ' ']) => {
                return Err("壁纸目录名不能以句点或空格结尾".into());
            }
            _ => resolved.push(part.as_os_str()),
        }
    }
    if !resolved.is_absolute() {
        return Err("无法识别壁纸目录".into());
    }
    if resolved.file_name().is_none() {
        resolved.push(LIBRARY);
    }
    Ok(resolved)
}

pub(super) fn plain_metadata(path: &Path) -> Option<fs::Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    (!meta.is_symlink()).then_some(meta)
}

pub(super) fn can_walk(path: &Path) -> bool {
    path.is_absolute() && path.file_name().is_some()
        && plain_metadata(path).is_some_and(|meta| meta.is_dir())
}

fn create_directory(path: &Path) -> Result<(), String> {
    if !path.try_exists().map_err(|error| error.to_string())? {
        fs::create_dir_all(path)
            .map_err(|error| format!("无法创建壁纸目录 {}：{error}", path.display()))?;
    }
    if !can_walk(path) {
        return Err(format!("请选择普通文件夹，不能使用文件或目录链接：{}", path.display()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        fs::OpenOptions::new()
            .access_mode(FILE_ADD_FILE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|error| format!("壁纸目录不可写 {}：{error}", path.display()))?;
    }
    Ok(())
}

fn create_layout(dir: &Path) -> Result<(), String> {
    if library_path(dir)? != dir {
        return Err("请选择专用的壁纸目录".into());
    }
    create_directory(dir)?;
    for category in CATEGORIES {
        create_directory(&dir.join(category))?;
    }
    Ok(())
}

struct Prepared {
    path: PathBuf,
    checked: Instant,
}

pub(super) fn prepare(dir: &Path, force: bool) -> Result<(), String> {
    static LAST: Mutex<Option<Prepared>> = Mutex::new(None);
    if !force {
        let recent = LAST.lock().unwrap_or_else(|error| error.into_inner()).as_ref().is_some_and(|entry| {
            entry.path == dir && entry.checked.elapsed() < Duration::from_secs(15)
        });
        if recent && can_walk(dir) {
            return Ok(());
        }
    }
    let result = create_layout(dir);
    *LAST.lock().unwrap_or_else(|error| error.into_inner()) = result.as_ref().ok().map(|_| Prepared {
        path: dir.to_path_buf(),
        checked: Instant::now(),
    });
    result
}

pub(crate) fn prepare_target(root: &Path, target: &Path) -> Result<(), String> {
    let category = target.parent().ok_or("无效的壁纸路径")?;
    if category.parent() != Some(root) || library_path(root)? != root || !can_walk(root) {
        return Err("下载目标不在壁纸库内，请重新选择目录".into());
    }
    create_directory(category)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn volume_and_share_roots_are_never_libraries() {
        for root in [r"Y:\", r"Y:\.", r"Y:\foo\..", r"\\?\Y:\", r"\\server\share\", r"\\?\UNC\server\share\"] {
            let result = library_path(Path::new(root)).unwrap();
            assert_eq!(result.file_name().unwrap(), LIBRARY, "{root}");
            assert_eq!(library_path(&result).unwrap(), result);
        }
        assert!(library_path(Path::new(r"Y:downloads")).is_err());
        assert_eq!(library_path(Path::new(r"Y:\自选")).unwrap(), Path::new(r"Y:\自选"));
    }

    #[test]
    fn creates_layout_before_download_and_reports_conflicts() {
        let root = std::env::temp_dir().join(format!("harbor-library-layout-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let conflict = root.join("游戏");
        fs::write(&conflict, b"original").unwrap();
        assert!(prepare(&root, true).is_err());
        assert_eq!(fs::read(&conflict).unwrap(), b"original");
        fs::remove_file(conflict).unwrap();
        prepare(&root, true).unwrap();
        assert!(CATEGORIES.iter().all(|name| root.join(name).is_dir()));
        assert!(prepare_target(&root, &root.join("游戏/已有.png")).is_ok());
        assert!(prepare_target(&root, &root.join("../outside/已有.png")).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
