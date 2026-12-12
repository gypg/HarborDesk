use crate::{
    startup::{command, same_command, Entry, Observation, StartupBackend},
    Preferences, Store,
};
use std::path::{Path, PathBuf};
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveReceipt {
    pub file_changed: bool,
    pub startup_changed: bool,
    pub backup: Option<PathBuf>,
    pub rollback_attempted: bool,
    pub rollback_succeeded: bool,
}
pub struct Session {
    root: PathBuf,
    backend: Box<dyn StartupBackend>,
    command: Entry,
    store: Option<Store>,
    pub saved: Option<Preferences>,
    pub draft: Option<Preferences>,
    pub startup: Result<Observation, String>,
    pub notice: String,
    pub last_receipt: SaveReceipt,
}
impl Session {
    pub fn open(
        root: &Path,
        executable: &Path,
        backend: Box<dyn StartupBackend>,
    ) -> Result<Self, String> {
        crate::validate_local_path(root)?;
        let mut s = Self {
            root: root.to_owned(),
            backend,
            command: command(executable)?,
            store: None,
            saved: None,
            draft: None,
            startup: Err("not read".into()),
            notice: String::new(),
            last_receipt: SaveReceipt::default(),
        };
        s.refresh();
        Ok(s)
    }
    pub fn path(&self) -> PathBuf {
        self.root.join("HarborDesk/Preferences/application.json")
    }
    pub fn read_only(&self) -> bool {
        self.store.is_none()
    }
    pub fn dirty(&self) -> bool {
        self.saved != self.draft
    }
    pub fn backend_description(&self) -> &str {
        self.backend.description()
    }
    pub fn registered(&self) -> bool {
        self.startup
            .as_ref()
            .is_ok_and(|o| o.registered(&self.command))
    }
    pub fn effective_autostart(&self) -> bool {
        self.startup
            .as_ref()
            .is_ok_and(|o| o.effective(&self.command))
    }
    pub fn refresh(&mut self) {
        self.startup = self.backend.read();
        match Store::open_in(&self.root) {
            Ok(store) => {
                self.notice = if store.migration_pending {
                    "legacy v1 loaded; migration only on Save (original backup retained)".into()
                } else {
                    "loaded; no changes applied".into()
                };
                let mut p = store.preferences().clone();
                if !store.path().exists() {
                    p.autostart = self.registered();
                }
                self.saved = Some(p.clone());
                self.draft = Some(p);
                self.store = Some(store);
            }
            Err(e) => {
                self.notice = format!("read-only: {e}");
                self.store = None;
                self.saved = None;
                self.draft = None;
            }
        }
    }
    pub fn edit(&mut self, next: Preferences) -> Result<(), String> {
        if self.read_only() {
            return Err("preferences are read-only".into());
        }
        // Validation at Save allows partially typed paths in the draft.
        self.draft = Some(next);
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.draft = self.saved.clone();
        self.notice = "draft cancelled; saved state retained".into();
    }
    /// Call only from the explicit Save UI action. Opening, editing, cancelling,
    /// refreshing and runtime consumers never invoke a system writer.
    pub fn save_explicit(&mut self) -> Result<SaveReceipt, String> {
        self.last_receipt = SaveReceipt::default();
        let result = self.save_transaction();
        let receipt = self.last_receipt.clone();
        self.refresh();
        self.last_receipt = receipt;
        match &result {
            Ok(r)=>self.notice=format!("saved; file_changed={} startup_changed={} registered={} effective={}{}",r.file_changed,r.startup_changed,self.registered(),self.effective_autostart(),if self.startup.as_ref().is_ok_and(|o|o.disabled_by_windows) {"; Windows Startup Apps has disabled this entry"} else {""}),
            Err(e)=>self.notice=format!("save failed; reloaded actual state: {e}; rollback_attempted={} rollback_succeeded={}",self.last_receipt.rollback_attempted,self.last_receipt.rollback_succeeded),
        }
        result
    }
    fn save_transaction(&mut self) -> Result<SaveReceipt, String> {
        let next = self.draft.clone().ok_or("preferences are read-only")?;
        next.validate()?;
        let prepared = self
            .store
            .as_ref()
            .ok_or("preferences are read-only")?
            .prepare(&next)?;
        let expected = self
            .startup
            .as_ref()
            .map_err(|e| format!("startup read unavailable: {e}"))?
            .clone();
        let actual = self.backend.read()?;
        if actual != expected {
            return Err("startup changed externally; refresh required".into());
        }
        if actual.entry.bytes.is_some() && !same_command(&actual.entry, &self.command) {
            return Err("startup value belongs to another installation; original retained".into());
        }
        let target = if next.autostart {
            self.command.clone()
        } else {
            Entry::default()
        };
        let changed = actual.entry != target;
        let file_changed = prepared.changed;
        if changed {
            // A backend error may occur after a write. Always read back and try
            // the same compare-guarded rollback, never assume an error is atomic.
            if let Err(e) = self.backend.compare_exchange(&actual.entry, &target) {
                self.rollback(&actual.entry, &target);
                return Err(format!("startup write: {e}"));
            }
            self.last_receipt.startup_changed = true;
        }
        let readback = self.backend.read();
        if !readback.as_ref().is_ok_and(|v| v.entry == target) {
            if changed {
                self.rollback(&actual.entry, &target);
            }
            return Err("startup readback failed".into());
        }
        match prepared.commit() {
            Ok(backup) => {
                self.last_receipt.file_changed = file_changed;
                self.last_receipt.backup = backup;
                Ok(self.last_receipt.clone())
            }
            Err(e) => {
                if changed {
                    self.rollback(&actual.entry, &target);
                }
                Err(format!("preferences commit: {e}"))
            }
        }
    }
    fn rollback(&mut self, original: &Entry, expected: &Entry) {
        self.last_receipt.rollback_attempted = true;
        let restored = (|| {
            let now = self.backend.read()?;
            if &now.entry == original {
                return Ok(());
            }
            if &now.entry != expected {
                return Err("external startup value prevents rollback".to_owned());
            }
            self.backend.compare_exchange(expected, original)?;
            if self.backend.read()?.entry != *original {
                return Err("rollback readback mismatch".to_owned());
            }
            Ok(())
        })();
        self.last_receipt.rollback_succeeded = restored.is_ok();
    }
}
