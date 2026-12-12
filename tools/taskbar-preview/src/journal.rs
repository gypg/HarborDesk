use crate::core::{validate, Error, Journal, Record};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf}};

pub const MAX_JSON: u64 = 32 * 1024;

/// Evidence output is create-only even if another process creates the chosen
/// name after CLI validation. It never replaces an existing report.
pub fn new_report(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::new("report_write"))?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)
        .map_err(|_| Error::new("report_write"))?;
    file.write_all(&bytes).map_err(|_| Error::new("report_write"))?;
    file.sync_all().map_err(|_| Error::new("report_write"))
}

pub fn read_json<T: DeserializeOwned>(path: &Path, code: &'static str) -> Result<T, Error> {
    let file = File::open(path).map_err(|_| Error::new(code))?;
    if file.metadata().map_err(|_| Error::new(code))?.len() > MAX_JSON {
        return Err(Error::new(code));
    }
    let mut bytes = Vec::new();
    file.take(MAX_JSON + 1).read_to_end(&mut bytes).map_err(|_| Error::new(code))?;
    if bytes.len() as u64 > MAX_JSON { return Err(Error::new(code)); }
    serde_json::from_slice(&bytes).map_err(|_| Error::new(code))
}

pub fn atomic_json(path: &Path, value: &impl Serialize, code: &'static str) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::new(code))?;
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    // Stale temporary files are preserved; never truncate a file we did not create.
    let mut f = OpenOptions::new().write(true).create_new(true).open(&temp)
        .map_err(|_| Error::new(code))?;
    let result = (|| {
        f.write_all(&bytes).map_err(|_| Error::new(code))?;
        f.sync_all().map_err(|_| Error::new(code))?;
        drop(f);
        replace(&temp, path).map_err(|_| Error::new(code))
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
    let a: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let b: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0 {
        Err(std::io::Error::last_os_error())
    } else { Ok(()) }
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> { fs::rename(from, to) }

pub struct FileJournal { pub path: PathBuf }
impl FileJournal {
    pub fn new(root: &Path) -> Self { Self { path: root.join("preview-wal-v1.json") } }
}
impl Journal for FileJournal {
    fn load(&mut self) -> Result<Option<Record>, Error> {
        match self.path.try_exists() {
            Ok(false) => return Ok(None),
            Err(_) => return Err(Error::new("journal_invalid")),
            _ => (),
        }
        // Read version before deserializing fields so a valid future format is
        // diagnosed distinctly. Both future and malformed files remain intact.
        let raw: serde_json::Value = read_json(&self.path, "journal_invalid")?;
        if raw.get("version").and_then(|v| v.as_u64()).is_some_and(|v| v > 1) {
            return Err(Error::new("journal_future"));
        }
        // Deserialize the original bytes again so duplicate known fields are
        // rejected rather than silently collapsed by Value's map.
        let record: Record = read_json(&self.path, "journal_invalid")?;
        validate(&record)?;
        Ok(Some(record))
    }
    fn save(&mut self, record: &Record) -> Result<(), Error> {
        validate(record)?;
        // Also refuses to replace an externally damaged/future WAL.
        if let Some(current) = self.load()? {
            if current.transaction != record.transaction || current.original != record.original {
                return Err(Error::new("journal_changed"));
            }
        }
        atomic_json(&self.path, record, "wal_write")
    }
    fn clear(&mut self) -> Result<(), Error> {
        self.load()?;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(Error::new("wal_write")),
        }
    }
}
