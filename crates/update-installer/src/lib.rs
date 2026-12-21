//! Only verified program payloads enter a transaction. User profile paths are
//! never installation destinations. Each transaction retains the old program.
mod package;
#[cfg(windows)]
mod process;
mod transaction;

pub use package::{
    prepare, verify_pe, verify_pe_signature, Prepared, SignatureStatus, MAX_EXPANDED_BYTES,
    MAX_PACKAGE_BYTES,
};
#[cfg(windows)]
pub use process::{
    launch_helper, probe, wait_parent, HelperRequest, ParentIdentity, ProbeReceipt, VerifiedParent,
};
pub use transaction::{execute, recover, InstallPlan, InstallReceipt, Journal, Step};

use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn nonce() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = regular_read(path)?;
    let mut hash = Sha256::new();
    let mut bytes = [0u8; 65536];
    loop {
        let n = file.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub(crate) fn reparse(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}
pub fn safe_directory(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("absolute directory required".into());
    }
    for part in path.ancestors() {
        let m = fs::symlink_metadata(part).map_err(|e| format!("{}: {e}", part.display()))?;
        if !m.is_dir() || reparse(&m) {
            return Err(format!("reparse/non-directory refused: {}", part.display()));
        }
    }
    Ok(())
}
pub fn regular_read(path: &Path) -> Result<File, String> {
    safe_directory(path.parent().ok_or("file has no parent")?)?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || reparse(&m) {
        return Err("regular non-reparse file required".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
    }
    let f = options.open(path).map_err(|e| e.to_string())?;
    if reparse(&f.metadata().map_err(|e| e.to_string())?) {
        return Err("reparse file refused".into());
    }
    Ok(f)
}
pub(crate) fn replace(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let a: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
        let b: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
        if unsafe {
            MoveFileExW(
                a.as_ptr(),
                b.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to).map_err(|e| e.to_string())
    }
}
pub fn atomic_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    safe_directory(path.parent().ok_or("missing parent")?)?;
    let temp = path.with_extension(format!("{}.tmp", nonce()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        replace(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = regular_read(path)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > 1024 * 1024 {
        return Err("JSON exceeds 1 MiB".into());
    }
    serde_json::from_reader(file).map_err(|e| e.to_string())
}
pub(crate) fn make_parents(root: &Path, name: &str) -> Result<PathBuf, String> {
    let dest = root.join(name);
    let parent = dest.parent().ok_or("missing parent")?;
    // All names already passed the portable allowlist; do not traverse reparses.
    let mut current = root.to_path_buf();
    safe_directory(&current)?;
    for part in parent
        .strip_prefix(root)
        .map_err(|e| e.to_string())?
        .components()
    {
        current.push(part);
        if !current.exists() {
            fs::create_dir(&current).map_err(|e| e.to_string())?;
        }
        safe_directory(&current)?;
    }
    Ok(dest)
}
