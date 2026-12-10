use super::{commit_atomic, read_snapshot, WriterLock};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "position-v1.json";
const LOCK: &str = ".position-v1.lock";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    origin: (i32, i32),
}

/// An independently persisted top-left window position, in screen pixels.
///
/// Each view passes its own profile-local directory. Opening or reading the
/// missing sidecar does not create a file. Signed coordinates are intentional:
/// a display can be left of, or above, the primary monitor. Native placement
/// clamps the point against the current work area when reopening the window.
pub struct PositionStore {
    dir: PathBuf,
    point: Option<(i32, i32)>,
    snapshot: Option<Vec<u8>>,
}

impl PositionStore {
    /// Read `position-v1.json` in this widget's directory, or return no position.
    pub fn open_in(dir: &Path) -> Result<Self, String> {
        let snapshot = read_snapshot(&dir.join(FILE))?;
        let point = snapshot
            .as_deref()
            .map(|bytes| {
                let record: Record = serde_json::from_slice(bytes)
                    .map_err(|err| format!("组件位置记录无法读取：{err}"))?;
                if record.version != 1 {
                    return Err(format!("不支持的组件位置版本：{}", record.version));
                }
                Ok(record.origin)
            })
            .transpose()?;
        Ok(Self {
            dir: dir.to_owned(),
            point,
            snapshot,
        })
    }

    /// Last saved or loaded position. `None` means use the normal initial placement.
    pub const fn get(&self) -> Option<(i32, i32)> {
        self.point
    }

    /// Persist a completed user move or a user zoom that changed the origin.
    /// Equal positions do not touch the disk. A stale writer never replaces a
    /// newer, damaged, or externally edited record.
    pub fn save(&mut self, origin: (i32, i32)) -> Result<(), String> {
        if self.point == Some(origin) {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir).map_err(|err| format!("无法创建组件位置目录：{err}"))?;
        let _lock = WriterLock::acquire(&self.dir.join(LOCK))?;
        let path = self.dir.join(FILE);
        if read_snapshot(&path)? != self.snapshot {
            return Err("组件位置已被其他窗口修改，请重新打开后再保存".to_owned());
        }
        let mut bytes =
            serde_json::to_vec_pretty(&Record { version: 1, origin }).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        commit_atomic(&self.dir, &path, &bytes, self.snapshot.as_deref())?;
        self.snapshot = Some(bytes);
        self.point = Some(origin);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "Harbor-position-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_are_lazy_signed_coordinates_round_trip_and_views_are_separate() {
        let t = Temp::new();
        let a = t.0.join("all");
        let b = t.0.join("today");
        let mut store = PositionStore::open_in(&a).unwrap();
        assert_eq!(store.get(), None);
        assert!(!a.exists());
        store.save((-1920, -180)).unwrap();
        assert_eq!(
            PositionStore::open_in(&a).unwrap().get(),
            Some((-1920, -180))
        );
        let modified = std::fs::metadata(a.join(FILE)).unwrap().modified().unwrap();
        store.save((-1920, -180)).unwrap();
        assert_eq!(
            std::fs::metadata(a.join(FILE)).unwrap().modified().unwrap(),
            modified
        );
        assert_eq!(PositionStore::open_in(&b).unwrap().get(), None);
        assert!(!b.exists());
    }

    #[test]
    fn two_writers_must_reopen_after_conflict() {
        let t = Temp::new();
        let mut a = PositionStore::open_in(&t.0).unwrap();
        let mut b = PositionStore::open_in(&t.0).unwrap();
        a.save((185, 60)).unwrap();
        assert!(b.save((40, 70)).is_err());
        assert_eq!(b.get(), None);
        let mut b = PositionStore::open_in(&t.0).unwrap();
        b.save((40, 70)).unwrap();
        assert!(a.save((300, 70)).is_err());
        assert_eq!(PositionStore::open_in(&t.0).unwrap().get(), Some((40, 70)));
    }

    #[test]
    fn malformed_future_and_unknown_fields_are_preserved_even_by_an_open_writer() {
        let t = Temp::new();
        let mut a = PositionStore::open_in(&t.0).unwrap();
        for bytes in [
            b"{bad".as_slice(),
            br#"{"version":9,"origin":[1,2]}"#,
            br#"{"version":1,"origin":[2,4],"extra":true}"#,
        ] {
            std::fs::write(t.0.join(FILE), bytes).unwrap();
            assert!(PositionStore::open_in(&t.0).is_err());
            assert!(a.save((8, 4)).is_err());
            assert_eq!(std::fs::read(t.0.join(FILE)).unwrap(), bytes);
        }
    }
}
