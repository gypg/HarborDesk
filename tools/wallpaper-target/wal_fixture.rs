//! File-backed test display; this binary links the transaction core only.
use harbor_wallpaper_core::{
    ApplyOutcome, BackendError, CompareSet, DesktopState, Error, Store, WallpaperBackend,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

struct Display(PathBuf);

impl Display {
    fn read(&self) -> DesktopState {
        serde_json::from_slice(&fs::read(self.0.join("display.json")).unwrap()).unwrap()
    }
    fn write(&self, state: &DesktopState, change: &str) {
        let temp = self.0.join("display.pending");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .unwrap();
        file.write_all(&serde_json::to_vec(state).unwrap()).unwrap();
        file.sync_all().unwrap();
        drop(file);
        fs::rename(temp, self.0.join("display.json")).unwrap();
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.0.join("writes.txt"))
            .unwrap();
        writeln!(log, "{change}").unwrap();
    }
}

impl WallpaperBackend for Display {
    fn snapshot(&mut self) -> Result<DesktopState, BackendError> {
        Ok(self.read())
    }
    fn compare_exchange_monitor(
        &mut self,
        id: &str,
        expected: &Option<String>,
        desired: &Option<String>,
    ) -> Result<CompareSet, BackendError> {
        let mut state = self.read();
        let Some(m) = state.monitors.iter_mut().find(|m| m.monitor_id == id) else {
            return Ok(CompareSet::Conflict);
        };
        if &m.path == desired {
            return Ok(CompareSet::AlreadyDesired);
        }
        if &m.path != expected {
            return Ok(CompareSet::Conflict);
        }
        m.path = desired.clone();
        self.write(&state, id);
        Ok(CompareSet::Changed)
    }
    fn compare_exchange_placement(&mut self, _: u32, _: u32) -> Result<CompareSet, BackendError> {
        panic!("static image fixture must not write the global placement")
    }
}

fn main() {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    assert_eq!(a.len(), 2);
    let root = Path::new(&a[1]).canonicalize().unwrap();
    assert_eq!(
        fs::read(root.join("fixture.marker")).unwrap(),
        b"HarborDesk test display\n"
    );
    let store = Store::open_in(root.join("journal")).unwrap();
    let mut b = Display(root);
    match a[0].to_str().unwrap() {
        "legacy-all" => {
            let mut candidate = b.read();
            for m in &mut candidate.monitors {
                m.path = Some(r"E:\QA\all.png".into())
            }
            assert!(matches!(
                store.apply(&mut b, candidate),
                Ok(ApplyOutcome::Applied(_))
            ));
            println!("two-display legacy preview");
        }
        #[cfg(feature = "scoped")]
        "single" => {
            assert!(matches!(
                store.preview_image(&mut b, r"E:\QA\one.png", Some("RIGHT")),
                Ok(ApplyOutcome::Applied(_))
            ));
            println!("right-display preview");
        }
        "recover" => {
            store.recover(&mut b).unwrap();
            println!("restored");
        }
        "conflict" => {
            assert!(matches!(store.recover(&mut b), Err(Error::Conflict(_))));
            println!("external edit retained");
        }
        "future" => {
            assert!(matches!(
                store.recover(&mut b),
                Err(Error::UnsupportedVersion(99))
            ));
            println!("future record retained");
        }
        "unknown-shape" => {
            assert!(matches!(store.recover(&mut b), Err(Error::CorruptJournal)));
            println!("unrecognized record retained");
        }
        _ => panic!("unknown fixture operation"),
    }
}
