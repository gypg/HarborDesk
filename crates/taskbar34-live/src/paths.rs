//! Reject reparse paths; pin checked directories without FILE_SHARE_DELETE.
//! A junction cannot be swapped underneath a transaction held by RootLock.
use crate::Error;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    path::{Component, Path, PathBuf},
};

pub struct DirectoryGuard {
    _pins: Vec<File>,
}
fn is_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}
pub fn reject_leaf(path: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(path) {
        Ok(m) if is_reparse(&m) => Err(Error::new("reparse_rejected")),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Error::new("storage_unavailable")),
    }
}
pub fn verify_regular(file: &File) -> Result<(), Error> {
    let metadata = file
        .metadata()
        .map_err(|_| Error::new("storage_unavailable"))?;
    if is_reparse(&metadata) {
        return Err(Error::new("reparse_rejected"));
    }
    if !metadata.is_file() {
        return Err(Error::new("storage_unavailable"));
    }
    Ok(())
}
pub fn read_regular(path: &Path) -> Result<File, Error> {
    reject_leaf(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options
        .open(path)
        .map_err(|_| Error::new("storage_unavailable"))?;
    verify_regular(&file)?;
    Ok(file)
}

pub fn pin_directory(root: &Path, create: bool) -> Result<DirectoryGuard, Error> {
    if !root.is_absolute() {
        return Err(Error::new("storage_path"));
    }
    let mut current = PathBuf::new();
    let mut pins = Vec::new();
    for component in root.components() {
        if matches!(component, Component::CurDir | Component::ParentDir) {
            return Err(Error::new("storage_path"));
        }
        current.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        reject_leaf(&current)?;
        if create
            && matches!(fs::symlink_metadata(&current),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            match fs::create_dir(&current) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(Error::new("storage_unavailable")),
            }
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::*;
            options
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options
            .open(&current)
            .map_err(|_| Error::new("storage_unavailable"))?;
        let metadata = file
            .metadata()
            .map_err(|_| Error::new("storage_unavailable"))?;
        if is_reparse(&metadata) {
            return Err(Error::new("reparse_rejected"));
        }
        if !metadata.is_dir() {
            return Err(Error::new("storage_unavailable"));
        }
        pins.push(file);
    }
    Ok(DirectoryGuard { _pins: pins })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::journal::{FileJournal, RootLock};
    use crate::Journal;
    use std::os::windows::process::CommandExt;
    fn root() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "harbor-taskbar34-reparse-{}-{n}",
            std::process::id()
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    fn junction(from: &Path, to: &Path) {
        let result=std::process::Command::new("powershell.exe")
            .args(["-NoProfile","-NonInteractive","-Command",
                "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:HARBOR34_LINK_FIXTURE -Target $env:HARBOR34_TARGET_FIXTURE | Out-Null"])
            .env("HARBOR34_LINK_FIXTURE",from).env("HARBOR34_TARGET_FIXTURE",to)
            .creation_flags(0x08000000).output().unwrap();
        assert!(result.status.success(), "owned junction fixture failed");
        assert!(is_reparse(&fs::symlink_metadata(from).unwrap()));
    }
    #[test]
    fn transaction_root_and_ancestor_junction_are_rejected_without_creating_files() {
        let root = root();
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        let link = root.join("link");
        junction(&link, &target);
        assert!(matches!(
            RootLock::acquire(&link),
            Err(Error {
                code: "reparse_rejected"
            })
        ));
        assert!(matches!(
            RootLock::acquire(&link.join("nested")),
            Err(Error {
                code: "reparse_rejected"
            })
        ));
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn wal_and_lock_reparse_leaves_are_rejected() {
        let root = root();
        let target = root.join("target");
        fs::create_dir(&target).unwrap();
        let transaction = root.join("transaction");
        fs::create_dir(&transaction).unwrap();
        let mut wal = FileJournal::new(&transaction);
        junction(&wal.path, &target);
        assert_eq!(wal.load().unwrap_err().code, "reparse_rejected");
        fs::remove_dir(&wal.path).unwrap();
        let lock = transaction.join("live-owner.lock");
        junction(&lock, &target);
        assert!(matches!(
            RootLock::acquire(&transaction),
            Err(Error {
                code: "reparse_rejected"
            })
        ));
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        fs::remove_dir(lock).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn live_directory_cannot_be_renamed_while_pinned() {
        let root = root();
        let transaction = root.join("transaction");
        let lock = RootLock::acquire(&transaction).unwrap();
        assert!(fs::rename(&transaction, root.join("moved")).is_err());
        drop(lock);
        fs::rename(&transaction, root.join("moved")).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
