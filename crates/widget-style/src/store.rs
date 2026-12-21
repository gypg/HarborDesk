use crate::{Kind, Preferences};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
pub const FILE_NAME: &str = "widget-style-v1.json";
const LIMIT: u64 = 32 * 1024;
pub struct Store {
    dir: PathBuf,
    kind: Kind,
    snapshot: Option<Vec<u8>>,
    prefs: Preferences,
}
impl Store {
    pub fn directory(kind: Kind) -> Result<PathBuf, String> {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("HarborDesk").join(kind.directory()))
            .ok_or_else(|| "找不到样式本地配置目录".into())
    }
    pub fn open_default(kind: Kind) -> Result<Self, String> {
        Self::open_in(Self::directory(kind)?, kind)
    }
    pub fn open_in(dir: impl Into<PathBuf>, kind: Kind) -> Result<Self, String> {
        let dir = dir.into();
        let snapshot = read(&dir.join(FILE_NAME))?;
        let prefs = match &snapshot {
            None => Preferences::defaults(kind),
            Some(b) => {
                let value: Preferences =
                    serde_json::from_slice(b).map_err(|e| format!("样式损坏，保留原字节：{e}"))?;
                value.validate(kind)?;
                value
            }
        };
        Ok(Self {
            dir,
            kind,
            snapshot,
            prefs,
        })
    }
    pub fn is_persisted(&self) -> bool {
        self.snapshot.is_some()
    }
    pub(crate) fn seed(&mut self, prefs: Preferences) -> Result<(), String> {
        prefs.validate(self.kind)?;
        if self.snapshot.is_none() {
            self.prefs = prefs;
        }
        Ok(())
    }
    pub fn preferences(&self) -> &Preferences {
        &self.prefs
    }
    pub fn save(&mut self, next: &Preferences) -> Result<bool, String> {
        self.save_with(next, || Ok(()))
    }
    // The hook exercises the real pre-replace failure path without environment
    // variables that could accidentally affect a normal product process.
    fn save_with(
        &mut self,
        next: &Preferences,
        before_replace: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        next.validate(self.kind)?;
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let lock_path = self.dir.join(".widget-style.writer");
        regular_or_missing(&lock_path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("样式写入锁被占用：{e}"))?;
        let target = self.dir.join(FILE_NAME);
        if read(&target)? != self.snapshot {
            return Err("样式已被其他进程更改，拒绝旧快照".into());
        }
        if self.snapshot.is_some() && next == &self.prefs {
            return Ok(false);
        }
        let mut bytes = serde_json::to_vec_pretty(next).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp = self
            .dir
            .join(format!(".widget-style-{}-{nonce}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            before_replace()?;
            if read(&target)? != self.snapshot {
                return Err("样式提交前快照已改变".into());
            }
            replace(&temp, &target).map_err(|e| e.to_string())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
        self.snapshot = Some(bytes);
        self.prefs = next.clone();
        Ok(true)
    }
}
fn regular_or_missing(path: &Path) -> Result<(), String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if !m.is_file() || m.file_type().is_symlink() || m.len() > LIMIT {
        return Err("样式文件不是有界普通文件".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("样式文件是重解析点".into());
        }
    }
    Ok(())
}
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    regular_or_missing(path)?;
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut b = Vec::new();
    f.take(LIMIT + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 > LIMIT {
        return Err("样式文件超过上限".into());
    }
    Ok(Some(b))
}
#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    // Match Rust file I/O at the raw Win32 rename boundary, including ordinary
    // long instance paths. Keep snapshot validation and replacement flags intact.
    let from = fs::canonicalize(from)?;
    let parent = fs::canonicalize(
        to.parent()
            .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "样式目标缺少目录"))?,
    )?;
    let to = parent.join(
        to.file_name()
            .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidInput, "样式目标缺少文件名"))?,
    );
    let f: Vec<_> = from.as_os_str().encode_wide().chain([0]).collect();
    let t: Vec<_> = to.as_os_str().encode_wide().chain([0]).collect();
    if unsafe {
        MoveFileExW(
            f.as_ptr(),
            t.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
#[cfg(not(windows))]
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let p = std::env::temp_dir().join(format!("style42-store-{}-{n}", std::process::id()));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn missing_open_does_not_create_sidecar_and_restart_roundtrips_all_materials() {
        let f = Fixture::new();
        let dir = f.0.join("not-created");
        let mut s = Store::open_in(&dir, Kind::Calendar).unwrap();
        assert!(!dir.exists());
        let mut p = s.preferences().clone();
        p.enabled = true;
        p.placed = true;
        p.bounds.x = -800;
        for (i, a) in p.appearances.iter_mut().enumerate() {
            a.material = crate::Material::ALL[i % 4];
            a.panel_color = i as u32 * 0x10101;
        }
        s.save(&p).unwrap();
        assert_eq!(Store::open_in(&dir, p.kind).unwrap().preferences(), &p);
        assert!(!s.save(&p).unwrap());
    }
    #[test]
    fn future_corrupt_empty_unknown_and_wrong_kind_are_authoritative() {
        let f = Fixture::new();
        let path = f.0.join(FILE_NAME);
        for bytes in [
            b"".to_vec(),
            b"{".to_vec(),
            b"null".to_vec(),
            b"{\"version\":99}".to_vec(),
            {
                let mut p = Preferences::defaults(Kind::Calendar);
                p.version = 2;
                serde_json::to_vec(&p).unwrap()
            },
            serde_json::to_vec(&Preferences::defaults(Kind::CountdownDays)).unwrap(),
            {
                let mut v = serde_json::to_value(Preferences::defaults(Kind::Calendar)).unwrap();
                v["extra"] = true.into();
                serde_json::to_vec(&v).unwrap()
            },
        ] {
            fs::write(&path, &bytes).unwrap();
            assert!(Store::open_in(&f.0, Kind::Calendar).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
    #[test]
    fn concurrent_stale_same_value_deletion_and_whitespace_edits_refuse_overwrite() {
        let f = Fixture::new();
        let mut first = Store::open_in(&f.0, Kind::Calendar).unwrap();
        let mut stale = Store::open_in(&f.0, Kind::Calendar).unwrap();
        let p = first.preferences().clone();
        first.save(&p).unwrap();
        assert!(stale.save(&p).is_err());
        for bytes in [
            None,
            Some(b"".to_vec()),
            Some(b" { \"newer\":true }".to_vec()),
        ] {
            let mut current = Store::open_in(&f.0, Kind::Calendar).unwrap();
            let path = f.0.join(FILE_NAME);
            if let Some(b) = &bytes {
                fs::write(&path, b).unwrap();
            } else {
                fs::remove_file(&path).unwrap();
            }
            assert!(current.save(&p).is_err());
            assert_eq!(read(&path).unwrap(), bytes);
            fs::write(&path, serde_json::to_vec(&p).unwrap()).unwrap();
        }
    }
    #[test]
    fn failure_before_replace_keeps_bytes_memory_and_cleans_temporary() {
        let f = Fixture::new();
        let mut s = Store::open_in(&f.0, Kind::CountdownDays).unwrap();
        let mut p = s.preferences().clone();
        s.save(&p).unwrap();
        let before = fs::read(f.0.join(FILE_NAME)).unwrap();
        p.enabled = true;
        assert!(s
            .save_with(&p, || Err("injected pre-replace failure".into()))
            .is_err());
        assert_eq!(fs::read(f.0.join(FILE_NAME)).unwrap(), before);
        assert!(!s.preferences().enabled);
        assert!(fs::read_dir(&f.0).unwrap().all(|p| !p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));
        s.save(&p).unwrap();
        assert!(Store::open_in(&f.0, p.kind).unwrap().preferences().enabled);
    }
    #[test]
    fn operating_system_writer_lock_blocks_another_writer_and_releases() {
        let f = Fixture::new();
        let mut s = Store::open_in(&f.0, Kind::Calendar).unwrap();
        let p = s.preferences().clone();
        let l = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(f.0.join(".widget-style.writer"))
            .unwrap();
        l.try_lock().unwrap();
        assert!(s.save(&p).is_err());
        drop(l);
        s.save(&p).unwrap();
    }
    #[test]
    fn legacy_v1_v2_and_layout_bytes_survive_style_edits() {
        let f = Fixture::new();
        let names = [
            "calendar-v1.json",
            "calendar-preferences-v2.json",
            "countdown-days-v1.json",
            "countdown-days-v2.json",
            "calendar-layout-v1.json",
        ];
        for name in names {
            fs::write(f.0.join(name), format!("  future or damaged {name}\r\n")).unwrap();
        }
        let mut s = Store::open_in(&f.0, Kind::Calendar).unwrap();
        let mut p = s.preferences().clone();
        p.appearances[2].panel_color = 0xabcdef;
        s.save(&p).unwrap();
        for name in names {
            assert_eq!(
                fs::read_to_string(f.0.join(name)).unwrap(),
                format!("  future or damaged {name}\r\n")
            );
        }
    }
}
