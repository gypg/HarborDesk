//! Explicit Dock child entry; opening a menu does not open a journal or change Explorer.
use std::{fs, path::Path, time::{SystemTime, UNIX_EPOCH}};
use taskbar_preview::{Controller, Error, Journal, Outcome};
use taskbar_preview::{isolated::{FileBackend, OwnershipLock}, journal::FileJournal};

pub fn run() -> Result<(), String> {
    taskbar_preview::native::run(None, None).map(|_| ()).map_err(|e| e.to_string())
}

fn exercise(root: &Path) -> Result<(), Error> {
    let _owner = OwnershipLock::acquire(root)?;
    let backend = FileBackend::new(root);
    backend.initialize(2)?;
    let mut c = Controller::new(backend, FileJournal::new(root));
    let checked = |ok| if ok { Ok(()) } else { Err(Error::new("taskbar_self_check")) };
    checked(c.preview("owned-dock-check".into())? == Outcome::Previewing)?;
    let applied = c.backend.state()?;
    checked(applied.snapshot.flags == 3 && applied.last_write_had_wal && c.journal.load()?.is_some())?;
    c.backend.user_flags(7, false)?; // An unrelated bit changed while the preview was active.
    checked(c.restore()? == Outcome::Restored)?;
    let restored = c.backend.state()?;
    checked(restored.snapshot.flags == 6 && restored.isolated_set_calls == 2 && c.journal.load()?.is_none())
}

pub fn self_check() -> Result<(), String> {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let root = std::env::temp_dir().join(format!("HarborTaskbarCheck-{}-{n}", std::process::id()));
    fs::create_dir(&root).map_err(|e| e.to_string())?;
    let checked = exercise(&root).map_err(|e| e.to_string());
    // Remove only our fixed fixture files. A pre-existing path never reaches this branch.
    for name in ["isolated-shell-v1.json", "preview-wal-v1.json", "session.lock"] {
        match fs::remove_file(root.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => (),
        }
    }
    fs::remove_dir(root).map_err(|e| e.to_string())?;
    checked
}
