use crate::model::{path_key, stable_id, Item, ItemKind, Snapshot, MAX_ITEMS};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

pub const DATA_DIR: &str = ".HarborDock39";
#[derive(Debug, Clone)]
pub struct ScopedRoot {
    path: PathBuf,
    references: Vec<PathBuf>,
}
impl ScopedRoot {
    pub fn open(path: &Path) -> Result<Self, String> {
        if !path.is_absolute() {
            return Err("请选择专用测试目录的绝对路径".into());
        }
        ordinary_chain(path)?;
        let path = plain(&fs::canonicalize(path).map_err(|e| e.to_string())?)?;
        if !path.is_dir() || path.parent().is_none() || path.components().count() < 3 {
            return Err("须选择磁盘内的专用测试目录".into());
        }
        #[cfg(windows)]
        {
            use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
            for id in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
                if let Ok(raw) = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) } {
                    let known = unsafe { raw.to_string() }.ok();
                    unsafe {
                        CoTaskMemFree(Some(raw.0.cast()));
                    }
                    if known
                        .as_ref()
                        .is_some_and(|known| path_key(known) == path_key(&path.to_string_lossy()))
                    {
                        return Err(
                            "请选择专用测试目录，系统桌面目录不作为本入口的操作根目录".into()
                        );
                    }
                }
            }
        }
        Ok(Self {
            path,
            references: Vec::new(),
        })
    }
    pub fn with_references(path: &Path, roots: &[PathBuf]) -> Result<Self, String> {
        let mut result = Self::open(path)?;
        for root in roots {
            let root = plain(root)?;
            if !root.is_absolute()
                || root
                    .components()
                    .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
            {
                return Err("桌面来源须为绝对路径".into());
            }
            if !result
                .references
                .iter()
                .any(|p| path_key(&p.to_string_lossy()) == path_key(&root.to_string_lossy()))
            {
                result.references.push(root);
            }
        }
        Ok(result)
    }
    pub fn references(&self) -> &[PathBuf] {
        &self.references
    }
    fn owner(&self, path: &Path) -> Option<&Path> {
        if path.starts_with(&self.path) {
            return Some(&self.path);
        }
        self.references
            .iter()
            .find(|root| path.parent() == Some(root.as_path()))
            .map(PathBuf::as_path)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn identity(&self) -> String {
        let mut id = path_key(&self.path.to_string_lossy());
        for root in &self.references {
            id.push('|');
            id.push_str(&path_key(&root.to_string_lossy()));
        }
        id
    }
    pub fn data_path(&self) -> PathBuf {
        self.path.join(DATA_DIR)
    }
    pub fn ensure_data(&self) -> Result<(), String> {
        ordinary_chain(&self.path)?;
        match fs::create_dir(self.data_path()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
        ordinary_chain(&self.data_path())?;
        if !self.data_path().is_dir() {
            return Err("收纳状态路径不是目录".into());
        }
        Ok(())
    }
    pub fn checked(&self, path: &Path, must_exist: bool) -> Result<PathBuf, String> {
        let path = plain(path)?;
        let owner = self.owner(&path).ok_or("路径越出状态根及已绑定桌面来源")?;
        let relative = path
            .strip_prefix(owner)
            .map_err(|_| "路径越出指定测试目录")?;
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err("路径不是根目录内的普通子项".into());
        }
        let parent = path.parent().ok_or("路径无父目录")?;
        ordinary_chain(parent)?;
        if must_exist {
            ordinary_chain(&path)?;
        } else if fs::symlink_metadata(&path).is_ok() {
            return Err("目标同名项已存在，未覆盖".into());
        }
        Ok(path)
    }
    pub fn direct_child(&self, path: &Path, must_exist: bool) -> Result<PathBuf, String> {
        let result = self.checked(path, must_exist)?;
        if result.parent() != Some(self.path())
            && !self
                .references
                .iter()
                .any(|root| result.parent() == Some(root.as_path()))
        {
            return Err("该操作只接受测试根目录的直接子项".into());
        }
        if result.file_name().and_then(|s| s.to_str()) == Some(DATA_DIR) {
            return Err("收纳状态目录不能作为文件项目".into());
        }
        Ok(result)
    }
    pub fn sibling_name(&self, source: &Path, name: &str) -> Result<PathBuf, String> {
        self.direct_child(source, true)?;
        let validated = self.filename(name)?;
        let destination = source
            .parent()
            .ok_or("源路径无父目录")?
            .join(validated.file_name().ok_or("文件名为空")?);
        self.direct_child(&destination, false)
    }
    pub fn filename(&self, name: &str) -> Result<PathBuf, String> {
        if name.trim() != name
            || name.is_empty()
            || name.len() > 200
            || name.ends_with('.')
            || name.ends_with(' ')
            || name
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
            || matches!(name, "." | ".." | DATA_DIR)
        {
            return Err("文件名须为单个普通名称".into());
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err("文件名使用 Windows 保留名称".into());
        }
        Ok(self.path.join(name))
    }
    pub fn item(&self, path: &Path, automatic: bool) -> Result<Item, String> {
        let path = self.direct_child(path, true)?;
        let kind = kind_for(&path);
        let text = path.to_str().ok_or("路径不是有效 Unicode")?.to_owned();
        Ok(Item {
            id: stable_id(&path_key(&text)),
            path: text,
            original_path: None,
            kind,
            automatic,
        })
    }
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        ordinary_chain(&self.path)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(|e| format!("读取测试根目录失败：{e}"))?
        {
            let entry = entry.map_err(|e| format!("读取目录项失败：{e}"))?;
            if entry.file_name() == DATA_DIR {
                continue;
            }
            let item = self.item(&entry.path(), true)?;
            let application =
                if item.kind == ItemKind::Shortcut && extension(&entry.path()) == "lnk" {
                    crate::shortcut::target(&entry.path())
                        .map(|p| application_path(&p))
                        .unwrap_or(true)
                } else {
                    item.kind != ItemKind::Folder && application_path(&entry.path())
                };
            entries.push((item, application));
            if entries.len() > MAX_ITEMS {
                return Err("目录超过项目资源预算，本次快照未准入，原引用保持不变".into());
            }
        }
        entries.sort_by_key(|(item, _)| path_key(&item.path));
        Ok(Snapshot {
            entries,
            complete: true,
        })
    }
    pub fn validate_state(&self, state: &crate::State) -> Result<(), String> {
        state.validate()?;
        for item in state.collections.iter().flat_map(|c| &c.items) {
            let path = Path::new(&item.path);
            let owner = self.owner(path).ok_or("状态引用越出绑定来源")?;
            let relative = path
                .strip_prefix(owner)
                .map_err(|_| "状态项目越出测试根目录")?;
            if relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err("状态项目含越界分量".into());
            }
            if let Some(original) = &item.original_path {
                let original = Path::new(original);
                if (original.parent() != Some(self.path())
                    && !self
                        .references
                        .iter()
                        .any(|root| original.parent() == Some(root.as_path())))
                    || !path.starts_with(self.data_path().join("collections"))
                {
                    return Err("归档项目路径与原路径不匹配测试根目录".into());
                }
                let suffix = path
                    .strip_prefix(self.data_path().join("collections"))
                    .map_err(|_| "归档路径前缀错误")?;
                let segments: Vec<_> = suffix.components().collect();
                if segments.len() != 2
                    || !segments[0]
                        .as_os_str()
                        .to_str()
                        .is_some_and(crate::model::valid_id)
                    || original.file_name() != path.file_name()
                {
                    return Err("归档路径须为集合目录内的原文件名".into());
                }
            } else if path.parent() != Some(self.path())
                && !self
                    .references
                    .iter()
                    .any(|root| path.parent() == Some(root.as_path()))
            {
                return Err("普通引用不是测试根目录的直接子项".into());
            }
        }
        Ok(())
    }
}
pub fn plain(path: &Path) -> Result<PathBuf, String> {
    let text = path.to_str().ok_or("路径不是有效 Unicode")?;
    #[cfg(windows)]
    {
        let text = text.strip_prefix(r"\\?\").unwrap_or(text);
        let bytes = text.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || bytes[2] != b'\\'
            || text[2..].contains(':')
        {
            return Err("请选择本地盘符绝对路径".into());
        }
        return Ok(PathBuf::from(text));
    }
    #[cfg(not(windows))]
    {
        Ok(PathBuf::from(text))
    }
}
pub fn ordinary_chain(path: &Path) -> Result<(), String> {
    ordinary_chain_inner(path, false)
}

/// Read-only desktop source chain check: rejects symlinks/junctions while
/// permitting Windows Cloud Files (OneDrive Known Folder Move) placeholders on
/// the desktop root itself so real User/Public Desktop snapshots complete.
pub fn ordinary_desktop_root(path: &Path) -> Result<(), String> {
    ordinary_chain_inner(path, true)
}

#[cfg(windows)]
fn is_cloud_reparse_point(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, WIN32_FIND_DATAW,
    };
    let raw: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe { FindFirstFileW(raw.as_ptr(), &mut data) };
    if handle == -1 || handle == 0 {
        return false;
    }
    unsafe { FindClose(handle) };
    let tag = data.dwReserved0;
    // IO_REPARSE_TAG_CLOUD (0x9000001A) .. IO_REPARSE_TAG_CLOUD_F (0x9000F01A)
    // and IO_REPARSE_TAG_ONEDRIVE (0x80000021). Never allow SYMLINK (0xA000000C)
    // or MOUNT_POINT/JUNCTION (0xA0000003).
    (tag & 0xFFFF_0FFF) == 0x9000_001A || tag == 0x8000_0021
}

fn ordinary_chain_inner(path: &Path, allow_cloud_root: bool) -> Result<(), String> {
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err("路径含相对分量".into());
        }
        current.push(part.as_os_str());
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let m = fs::symlink_metadata(&current)
            .map_err(|e| format!("路径不可访问：{}：{e}", current.display()))?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                if allow_cloud_root && is_cloud_reparse_point(&current) {
                    continue;
                }
                return Err("测试目录路径含重解析点".into());
            }
        }
        if m.file_type().is_symlink() {
            return Err("测试目录路径含符号链接".into());
        }
    }
    Ok(())
}
pub fn kind_for(path: &Path) -> ItemKind {
    if path.is_dir() {
        ItemKind::Folder
    } else if matches!(extension(path).as_str(), "lnk" | "url" | "appref-ms") {
        ItemKind::Shortcut
    } else {
        ItemKind::File
    }
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
fn application_path(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "exe" | "com" | "bat" | "cmd" | "msi" | "appref-ms" | "url"
    )
}
pub fn fingerprint(path: &Path) -> Result<String, String> {
    ordinary_chain(path)?;
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > 128 * 1024 * 1024 {
        return Err("可逆文件操作接受 128 MiB 内普通文件或快捷方式；文件夹使用引用操作".into());
    }
    let mut sha = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    Ok(format!("{}:{:x}", metadata.len(), sha.finalize()))
}
pub fn move_no_replace(source: &Path, destination: &Path) -> Result<(), String> {
    ordinary_chain(source)?;
    ordinary_chain(destination.parent().ok_or("目标父路径不存在")?)?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err("目标同名项已存在，保留源文件".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let src: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), 0x8) } == 0 {
            return Err(format!("文件移动失败：{}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(source, destination).map_err(|e| e.to_string())?;
        if let Err(e) = fs::remove_file(source) {
            let _ = fs::remove_file(destination);
            return Err(e.to_string());
        }
        Ok(())
    }
}
