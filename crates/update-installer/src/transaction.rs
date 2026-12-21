use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallPlan {
    pub schema: u32,
    pub target: PathBuf,
    pub old_sha256: String,
    pub prepared: Prepared,
}
impl InstallPlan {
    pub fn new(target: &Path, prepared: Prepared) -> Result<Self, String> {
        prepared.validate()?;
        if target.file_name().and_then(|n| n.to_str()) != Some("HarborDock.exe") {
            return Err("installation target must be HarborDock.exe".into());
        }
        let canonical = target.canonicalize().map_err(|e| e.to_string())?;
        safe_directory(target.parent().ok_or("missing install root")?)?;
        if canonical.starts_with(
            prepared
                .directory
                .canonicalize()
                .map_err(|e| e.to_string())?,
        ) {
            return Err("install root cannot be the staging tree".into());
        }
        let old_sha256 = hash_file(&canonical)?;
        Ok(Self {
            schema: 1,
            target: canonical,
            old_sha256,
            prepared,
        })
    }
    pub(crate) fn validate_for_launch(&self) -> Result<(), String> {
        if self.schema != 1
            || self.target.file_name().and_then(|n| n.to_str()) != Some("HarborDock.exe")
        {
            return Err("invalid install plan".into());
        }
        self.prepared.validate()?;
        safe_directory(self.target.parent().ok_or("missing install root")?)?;
        if hash_file(&self.target)? != self.old_sha256 {
            return Err("installed executable identity changed; transaction refused".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: String,
    pub old_sha256: Option<String>,
    pub new_sha256: String,
    /// Write-ahead intent: recovery covers a crash between replacement and ack.
    pub intent: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub schema: u32,
    pub root: PathBuf,
    pub directory: PathBuf,
    pub state: String,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallReceipt {
    pub status: String,
    pub target: PathBuf,
    pub transaction: PathBuf,
    pub old_sha256: String,
    pub new_sha256: String,
    pub backup_sha256: Option<String>,
    pub error: Option<String>,
    pub rollback_error: Option<String>,
    pub profile_paths_touched: usize,
    #[cfg(windows)]
    pub probe: Option<ProbeReceipt>,
}

struct Lock {
    path: PathBuf,
    file: Option<File>,
}
impl Lock {
    fn acquire(root: &Path) -> Result<Self, String> {
        let path = root.join(".harbor-update.lock");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let mut file = options.open(&path).map_err(|e| {
            format!("installation is locked (recover unfinished transaction first): {e}")
        })?;
        let meta = format!(
            "{{\"pid\":{},\"started_unix\":{}}}\n",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        );
        let _ = file.write_all(meta.as_bytes());
        let _ = file.sync_all();
        Ok(Self {
            path,
            file: Some(file),
        })
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

fn existing_hash(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => hash_file(path).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
fn sync_copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut source = regular_read(from)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|e| e.to_string())?;
    std::io::copy(&mut source, &mut file).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

/// Runs a real native version probe and then an optional host-specific health
/// contract. A failing contract restores every changed program file.
pub fn execute(
    plan: &InstallPlan,
    health: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<InstallReceipt, String> {
    plan.validate_for_launch()?;
    let root = plan.target.parent().ok_or("missing root")?;
    let _lock = Lock::acquire(root)?;
    let directory = root.join(format!(".harbor-update-{}", nonce()));
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    fs::create_dir(directory.join("backup")).map_err(|e| e.to_string())?;
    fs::create_dir(directory.join("new")).map_err(|e| e.to_string())?;
    let mut journal = Journal {
        schema: 1,
        root: root.to_path_buf(),
        directory: directory.clone(),
        state: "preparing".into(),
        steps: vec![],
    };
    let mut receipt = InstallReceipt {
        status: "failed_before_swap".into(),
        target: plan.target.clone(),
        transaction: directory.clone(),
        old_sha256: plan.old_sha256.clone(),
        new_sha256: plan.prepared.files["HarborDock.exe"].clone(),
        backup_sha256: None,
        error: None,
        rollback_error: None,
        profile_paths_touched: 0,
        #[cfg(windows)]
        probe: None,
    };
    let result = (|| {
        // Copy and sync every backup and candidate before the first swap.
        for (name, new_sha256) in &plan.prepared.files {
            let dest = make_parents(root, name)?;
            let old_sha256 = existing_hash(&dest)?;
            if let Some(old) = &old_sha256 {
                let backup = make_parents(&directory.join("backup"), name)?;
                sync_copy(&dest, &backup)?;
                if hash_file(&backup)? != *old {
                    return Err("backup content mismatch".into());
                }
            }
            let staged = make_parents(&directory.join("new"), name)?;
            sync_copy(&plan.prepared.directory.join(name), &staged)?;
            if hash_file(&staged)? != *new_sha256 {
                return Err("candidate content changed".into());
            }
            journal.steps.push(Step {
                name: name.clone(),
                old_sha256,
                new_sha256: new_sha256.clone(),
                intent: false,
            });
        }
        receipt.backup_sha256 = Some(hash_file(&directory.join("backup/HarborDock.exe"))?);
        if receipt.backup_sha256.as_deref() != Some(&plan.old_sha256) {
            return Err("old binary backup identity mismatch".into());
        }
        journal.state = "applying".into();
        atomic_json(&directory.join("journal.json"), &journal)?;
        // HarborDock last: a completed binary switch implies metadata was applied.
        let mut order: Vec<usize> = (0..journal.steps.len()).collect();
        order.sort_by_key(|i| journal.steps[*i].name == "HarborDock.exe");
        for i in order {
            let step = &journal.steps[i];
            let dest = root.join(&step.name);
            safe_directory(dest.parent().ok_or("missing parent")?)?;
            if existing_hash(&dest)? != step.old_sha256 {
                return Err(format!("destination changed before swap: {}", step.name));
            }
            journal.steps[i].intent = true;
            atomic_json(&directory.join("journal.json"), &journal)?;
            replace(&directory.join("new").join(&journal.steps[i].name), &dest)?;
            if hash_file(&dest)? != journal.steps[i].new_sha256 {
                return Err("post-swap content mismatch".into());
            }
        }
        #[cfg(windows)]
        {
            receipt.probe = Some(probe(
                &plan.target,
                &plan.prepared.version,
                std::time::Duration::from_secs(8),
            )?);
        }
        health(&plan.target)?;
        journal.state = "committed".into();
        atomic_json(&directory.join("journal.json"), &journal)?;
        Ok(())
    })();
    match result {
        Ok(()) => receipt.status = "installed".into(),
        Err(e) => {
            receipt.error = Some(e);
            if journal.steps.iter().any(|s| s.intent) {
                match rollback(&mut journal) {
                    Ok(()) => receipt.status = "rolled_back".into(),
                    Err(e) => {
                        receipt.status = "rollback_failed".into();
                        receipt.rollback_error = Some(e);
                    }
                }
            }
        }
    }
    atomic_json(&directory.join("receipt.json"), &receipt)?;
    Ok(receipt)
}

fn rollback(journal: &mut Journal) -> Result<(), String> {
    validate_journal(journal)?;
    // Verify all paths and backups before restoring any target.
    for step in journal.steps.iter().filter(|s| s.intent) {
        if let Some(old) = &step.old_sha256 {
            if hash_file(&journal.directory.join("backup").join(&step.name))? != *old {
                return Err(format!("backup changed: {}", step.name));
            }
        }
        let actual = existing_hash(&journal.root.join(&step.name))?;
        if actual != step.old_sha256 && actual.as_deref() != Some(&step.new_sha256) {
            return Err(format!(
                "rollback destination changed externally: {}",
                step.name
            ));
        }
    }
    for step in journal.steps.iter().rev().filter(|s| s.intent) {
        let dest = journal.root.join(&step.name);
        if existing_hash(&dest)? == step.old_sha256 {
            continue;
        }
        if let Some(old) = &step.old_sha256 {
            let restore = journal.directory.join(format!("restore-{}", nonce()));
            sync_copy(&journal.directory.join("backup").join(&step.name), &restore)?;
            replace(&restore, &dest)?;
            if hash_file(&dest)? != *old {
                return Err("restore content mismatch".into());
            }
        } else {
            fs::remove_file(&dest).map_err(|e| e.to_string())?;
        }
    }
    journal.state = "rolled_back".into();
    atomic_json(&journal.directory.join("journal.json"), journal)
}
fn validate_journal(journal: &Journal) -> Result<(), String> {
    if journal.schema != 1
        || journal.steps.len() > 512
        || journal.directory.parent() != Some(journal.root.as_path())
        || !journal
            .directory
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".harbor-update-"))
    {
        return Err("invalid recovery journal identity".into());
    }
    safe_directory(&journal.root)?;
    safe_directory(&journal.directory)?;
    let mut seen = BTreeMap::new();
    for s in &journal.steps {
        if !package::allowed(&s.name) || seen.insert(s.name.to_lowercase(), ()).is_some() {
            return Err("invalid recovery path".into());
        }
        safe_directory(
            journal
                .root
                .join(&s.name)
                .parent()
                .ok_or("missing parent")?,
        )?;
    }
    Ok(())
}
/// Explicit recovery after interruption. Restores only allowlisted payloads
/// whose bytes match the old/new journal identities; backups remain available.
pub fn recover(path: &Path) -> Result<(), String> {
    let mut journal: Journal = read_json(path)?;
    validate_journal(&journal)?;
    if path.canonicalize().map_err(|e| e.to_string())?
        != journal
            .directory
            .join("journal.json")
            .canonicalize()
            .map_err(|e| e.to_string())?
    {
        return Err("journal path identity mismatch".into());
    }
    if journal.state == "committed" || journal.state == "rolled_back" {
        return Ok(());
    }
    // A live helper holds this file without FILE_SHARE_DELETE. Removing a stale
    // lock succeeds only after that process released its installation handle.
    let lock = journal.root.join(".harbor-update.lock");
    if lock.exists() {
        fs::remove_file(&lock).map_err(|e| format!("live installation lock: {e}"))?;
    }
    let _lock = Lock::acquire(&journal.root)?;
    rollback(&mut journal)
}
