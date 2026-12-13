//! In-memory Shell port and explicit file-backed QA port. No Explorer access.
use crate::model::{ShellPort, Snapshot, Target, NO_ICONS};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone)]
pub struct MemoryShell {
    pub state: Rc<RefCell<Snapshot>>,
    pub writes: Rc<Cell<usize>>,
    pub fail: Rc<Cell<bool>>,
}
impl MemoryShell {
    pub fn new(hidden: bool) -> Self {
        Self {
            state: Rc::new(RefCell::new(Snapshot {
                target: Target {
                    session: 1,
                    desktop: "synthetic-desktop".into(),
                    explorer_pid: 42,
                    explorer_started: 1234,
                    shell_window: 10,
                    view_window: 11,
                },
                flags: 0x20 | if hidden { NO_ICONS } else { 0 },
                witness: 1,
            })),
            writes: Rc::new(Cell::new(0)),
            fail: Rc::new(Cell::new(false)),
        }
    }
    pub fn external_choice(&self, hidden: bool) {
        let mut state = self.state.borrow_mut();
        state.flags = (state.flags & !NO_ICONS) | if hidden { NO_ICONS } else { 0 };
        state.witness += 1;
    }
}
impl ShellPort for MemoryShell {
    fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(self.state.borrow().clone())
    }
    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String> {
        if self.fail.get() {
            return Err("injected Shell failure".into());
        }
        if &*self.state.borrow() != expected {
            return Err("Shell compare conflict".into());
        }
        self.external_choice(hidden);
        self.writes.set(self.writes.get() + 1);
        self.snapshot()
    }
}

/// Only compiled into the manager with qa-fixture; fixture location is explicit.
/// Its JSON Snapshot must already exist, and is never a Shell lookup hint.
pub struct FileShell {
    path: PathBuf,
}
impl FileShell {
    pub fn open(path: &Path) -> Result<Self, String> {
        if !path.is_absolute() {
            return Err("fixture path must be absolute".into());
        }
        let value = Self {
            path: path.to_path_buf(),
        };
        value.snapshot()?;
        Ok(value)
    }
}
impl ShellPort for FileShell {
    fn snapshot(&self) -> Result<Snapshot, String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(&self.path)
            .map_err(|e| e.to_string())?
            .take(16_385)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16_384 {
            return Err("fixture too large".into());
        }
        let value: Snapshot = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if !value.target.desktop.starts_with("synthetic-") {
            return Err("not a synthetic target".into());
        }
        Ok(value)
    }
    fn compare_set(&mut self, expected: &Snapshot, hidden: bool) -> Result<Snapshot, String> {
        if &self.snapshot()? != expected {
            return Err("fixture compare conflict".into());
        }
        let mut next = expected.clone();
        next.flags = (next.flags & !NO_ICONS) | if hidden { NO_ICONS } else { 0 };
        next.witness = next
            .witness
            .checked_add(1)
            .ok_or("fixture witness overflow")?;
        let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        crate::store::atomic_write(&self.path, &bytes)?;
        Ok(next)
    }
}
