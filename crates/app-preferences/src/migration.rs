//! Atomic data-directory resolution and two-phase migration with failure rollback,
//! cross-process conflict detection, and upgrade/rollback preservation.
//!
//! `Preferences/application.json` and `Preferences/data-root.json` always remain
//! anchored under `<LOCALAPPDATA>/HarborDesk/Preferences` so every process,
//! upgrade, and rollback can reliably locate the active data root.

use crate::{
    store::{atomic_replace, nonce, reparse, safe_ancestors, write_new},
    validate_local_path, Store,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const DATA_ROOT_FILE: &str = "data-root.json";
pub const DATA_ROOT_SCHEMA: u32 = 1;
pub const DATA_ROOT_MAX_BYTES: usize = 4096;
const LOCK_TIMEOUT: Duration = Duration::from_millis(500);
const RESERVED_PREFERENCES_DIR: &str = "preferences";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DataRootRecord {
    pub schema: u32,
    pub active_root: String,
    pub previous_root: String,
    pub migration_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationReceipt {
    pub source: PathBuf,
    pub target: PathBuf,
    pub files_migrated: usize,
    pub bytes_migrated: u64,
    pub pointer_backup: Option<PathBuf>,
    pub source_cleanup_warnings: Vec<String>,
    pub noop: bool,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationFault {
    FailDuringCopy,
    FailBeforePointerCommit,
    FailDuringPointerCommit,
    SimulateExternalPointerConflict,
}

/// Default HarborDesk data root under a `LOCALAPPDATA` directory.
pub fn default_data_root(local_app_data: &Path) -> PathBuf {
    local_app_data.join("HarborDesk")
}

/// Path to the anchored `Preferences` directory under `LOCALAPPDATA`.
pub fn preferences_dir(local_app_data: &Path) -> PathBuf {
    default_data_root(local_app_data).join("Preferences")
}

/// Path to `data-root.json` under `LOCALAPPDATA/HarborDesk/Preferences`.
pub fn data_root_pointer_path(local_app_data: &Path) -> PathBuf {
    preferences_dir(local_app_data).join(DATA_ROOT_FILE)
}

/// Resolves the active HarborDesk data root for production consumers.
/// Never creates files or directories; safely falls back to `<LOCALAPPDATA>/HarborDesk`
/// if `data-root.json` is missing, unreadable, or points to an unavailable directory,
/// preserving seamless upgrade and rollback compatibility.
pub fn resolve_data_root(local_app_data: &Path) -> PathBuf {
    let default_root = default_data_root(local_app_data);
    if crate::trial::active() || validate_local_path(local_app_data).is_err() {
        return default_root;
    }
    let pointer = data_root_pointer_path(local_app_data);
    let Ok(Some(bytes)) = read_pointer_bytes(&pointer) else {
        return default_root;
    };
    let Ok(record) = decode_record(&bytes) else {
        return default_root;
    };
    if record.active_root.is_empty() {
        return default_root;
    }
    let candidate = PathBuf::from(&record.active_root);
    if validate_local_path(&candidate).is_err() || safe_ancestors(&candidate).is_err() {
        return default_root;
    }
    match fs::symlink_metadata(&candidate) {
        Ok(m) if m.is_dir() && !reparse(&m) => candidate,
        _ => default_root,
    }
}

/// Resolves the effective wallpaper library root:
/// explicit `wallpaperDirectory` from `application.json` (if valid local path),
/// otherwise `<active_data_root>/Wallpapers`. Never writes to disk.
pub fn resolve_wallpaper_root(local_app_data: &Path) -> PathBuf {
    if crate::trial::active() {
        return default_data_root(local_app_data).join("Wallpapers");
    }
    if let Ok((prefs, _)) = Store::read_only_in(local_app_data) {
        if !prefs.wallpaper_directory.is_empty() {
            let candidate = PathBuf::from(&prefs.wallpaper_directory);
            if validate_local_path(&candidate).is_ok() && safe_ancestors(&candidate).is_ok() {
                return candidate;
            }
        }
    }
    resolve_data_root(local_app_data).join("Wallpapers")
}

/// Atomically migrates HarborDesk data subtrees (everything except the anchored
/// `Preferences/` folder) from the current active data root to `requested_target`.
/// Passing an empty `requested_target` migrates cleanly back to `<LOCALAPPDATA>/HarborDesk`
/// for upgrade/rollback preservation.
pub fn migrate_data_directory(
    local_app_data: &Path,
    requested_target: &str,
) -> Result<MigrationReceipt, String> {
    migrate_data_directory_with_fault(local_app_data, requested_target, None)
}

#[doc(hidden)]
pub fn migrate_data_directory_with_fault(
    local_app_data: &Path,
    requested_target: &str,
    fault: Option<MigrationFault>,
) -> Result<MigrationReceipt, String> {
    validate_local_path(local_app_data)?;
    let default_root = default_data_root(local_app_data);
    let pref_dir = preferences_dir(local_app_data);
    let pointer_path = pref_dir.join(DATA_ROOT_FILE);

    safe_ancestors(&pref_dir)?;
    fs::create_dir_all(&pref_dir).map_err(|e| format!("create preferences directory: {e}"))?;
    safe_ancestors(&pref_dir)?;

    let _lock = MigrationLock::acquire(&pref_dir)?;

    let pointer_before = read_pointer_bytes(&pointer_path)?;
    let current_record = match &pointer_before {
        Some(bytes) => Some(decode_record(bytes)?),
        None => None,
    };
    let source = match &current_record {
        Some(r) if !r.active_root.is_empty() => PathBuf::from(&r.active_root),
        _ => default_root.clone(),
    };
    validate_local_path(&source)?;
    safe_ancestors(&source)?;

    let target_trimmed = requested_target.trim();
    let returning_to_default = target_trimmed.is_empty()
        || normalize_key(Path::new(target_trimmed)) == normalize_key(&default_root);
    let target = if returning_to_default {
        default_root.clone()
    } else {
        let p = PathBuf::from(target_trimmed);
        validate_local_path(&p)?;
        safe_ancestors(&p)?;
        p
    };

    if normalize_key(&source) == normalize_key(&target) {
        return Ok(MigrationReceipt {
            source,
            target,
            files_migrated: 0,
            bytes_migrated: 0,
            pointer_backup: None,
            source_cleanup_warnings: Vec::new(),
            noop: true,
        });
    }

    if is_nested_path(&source, &target) || is_nested_path(&target, &source) {
        return Err("data migration refused: target and source directories overlap".into());
    }

    // Validate target availability: must not exist, or must be an empty real directory
    // (or the default HarborDesk root containing only Preferences/).
    let target_existed = match fs::symlink_metadata(&target) {
        Ok(m) => {
            if !m.is_dir() || reparse(&m) {
                return Err("data migration refused: target is not a regular directory".into());
            }
            for entry in fs::read_dir(&target).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if returning_to_default && name == RESERVED_PREFERENCES_DIR {
                    continue;
                }
                return Err(format!(
                    "data migration refused: target directory is not empty ({})",
                    entry.file_name().to_string_lossy()
                ));
            }
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(format!("inspect migration target: {e}")),
    };

    let target_parent = target
        .parent()
        .ok_or("data migration refused: target has no parent directory")?;
    safe_ancestors(target_parent)?;
    fs::create_dir_all(target_parent)
        .map_err(|e| format!("prepare target parent directory: {e}"))?;
    safe_ancestors(target_parent)?;

    // Scan source entries (skip anchored Preferences/ when migrating out of default root).
    let skip_preferences = normalize_key(&source) == normalize_key(&default_root);
    let mut top_entries = Vec::new();
    let mut source_manifest = Vec::new();
    if source.exists() {
        let sm = fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
        if !sm.is_dir() || reparse(&sm) {
            return Err("data migration refused: source is not a regular directory".into());
        }
        for entry in fs::read_dir(&source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            if skip_preferences && name.to_string_lossy().eq_ignore_ascii_case(RESERVED_PREFERENCES_DIR)
            {
                continue;
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if reparse(&meta) {
                return Err(format!(
                    "data migration refused: reparse entry in source ({})",
                    name.to_string_lossy()
                ));
            }
            scan_tree(&path, Path::new(&name), &mut source_manifest)?;
            top_entries.push(name);
        }
    }

    // Phase 1: Stage & verify all source files on target's volume.
    let migration_id = nonce();
    let staging = target_parent.join(format!(".harbor-migrate-{migration_id}.staging"));
    let mut staging_guard = DirCleanupGuard::new(staging.clone());
    fs::create_dir(&staging).map_err(|e| format!("create migration staging directory: {e}"))?;

    let mut files_migrated = 0usize;
    let mut bytes_migrated = 0u64;
    let mut staged_digests = Vec::with_capacity(source_manifest.len());

    let copy_result = (|| -> Result<(), String> {
        for item in &source_manifest {
            let src_path = source.join(&item.rel);
            let dst_path = staging.join(&item.rel);
            if item.is_dir {
                fs::create_dir_all(&dst_path).map_err(|e| format!("stage dir: {e}"))?;
            } else {
                if let Some(parent) = dst_path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("stage parent: {e}"))?;
                }
                let (len, digest) = copy_and_hash(&src_path, &dst_path)?;
                files_migrated += 1;
                bytes_migrated = bytes_migrated.saturating_add(len);
                staged_digests.push((item.rel.clone(), len, digest));
                if fault == Some(MigrationFault::FailDuringCopy) {
                    return Err("injected fault: copy interrupted".into());
                }
            }
        }
        // Verify every staged file matches its source digest & exact byte length.
        for (rel, expected_len, expected_digest) in &staged_digests {
            let dst_path = staging.join(rel);
            let (actual_len, actual_digest) = hash_file(&dst_path)?;
            if actual_len != *expected_len || actual_digest != *expected_digest {
                return Err(format!(
                    "migration integrity mismatch for {}",
                    rel.display()
                ));
            }
        }
        Ok(())
    })();

    if let Err(err) = copy_result {
        drop(staging_guard);
        return Err(err);
    }

    if fault == Some(MigrationFault::SimulateExternalPointerConflict) {
        let external = DataRootRecord {
            schema: DATA_ROOT_SCHEMA,
            active_root: source.to_string_lossy().into_owned(),
            previous_root: String::new(),
            migration_id: format!("external-{}", nonce()),
        };
        let ext_bytes = encode_record(&external)?;
        let ext_tmp = pref_dir.join(format!(".data-root-ext-{}.tmp", nonce()));
        write_new(&ext_tmp, &ext_bytes)?;
        atomic_replace(&ext_tmp, &pointer_path)?;
    }

    // Cross-process conflict check before touching target or pointer.
    if read_pointer_bytes(&pointer_path)? != pointer_before {
        drop(staging_guard);
        return Err("data root changed externally during migration; original preserved".into());
    }

    if fault == Some(MigrationFault::FailBeforePointerCommit) {
        drop(staging_guard);
        return Err("injected fault: aborted before commit".into());
    }

    // Phase 2: Promote staged entries into target, tracking exact rollback operations.
    let mut created_target_dir = false;
    let mut promoted_entries: Vec<PathBuf> = Vec::new();
    let promote_result = (|| -> Result<(), String> {
        if !target_existed {
            // Fast atomic directory rename on same volume.
            fs::rename(&staging, &target).map_err(|e| format!("promote staging directory: {e}"))?;
            staging_guard.disarm();
            created_target_dir = true;
            return Ok(());
        }
        for name in &top_entries {
            let staged_item = staging.join(name);
            let target_item = target.join(name);
            fs::rename(&staged_item, &target_item)
                .map_err(|e| format!("promote entry {}: {e}", name.to_string_lossy()))?;
            promoted_entries.push(target_item);
        }
        Ok(())
    })();

    if let Err(err) = promote_result {
        rollback_target(&target, created_target_dir, &promoted_entries);
        drop(staging_guard);
        return Err(err);
    }

    // Prepare durable pointer commit + backup.
    let next_record = DataRootRecord {
        schema: DATA_ROOT_SCHEMA,
        active_root: if returning_to_default {
            String::new()
        } else {
            target.to_string_lossy().into_owned()
        },
        previous_root: if normalize_key(&source) == normalize_key(&default_root) {
            String::new()
        } else {
            source.to_string_lossy().into_owned()
        },
        migration_id: migration_id.clone(),
    };
    let next_bytes = encode_record(&next_record)?;
    let temp_pointer = pref_dir.join(format!(".data-root-{migration_id}.tmp"));
    let mut pointer_backup = None;

    let commit_result = (|| -> Result<(), String> {
        write_new(&temp_pointer, &next_bytes)?;
        if let Some(original) = &pointer_before {
            let backup = pref_dir.join(format!("{DATA_ROOT_FILE}.before-{migration_id}"));
            write_new(&backup, original)?;
            pointer_backup = Some(backup);
        }
        if read_pointer_bytes(&pointer_path)? != pointer_before {
            return Err("data root changed externally before pointer commit".into());
        }
        if fault == Some(MigrationFault::FailDuringPointerCommit) {
            return Err("injected fault: pointer commit failed".into());
        }
        atomic_replace(&temp_pointer, &pointer_path)
    })();

    if let Err(err) = commit_result {
        let _ = fs::remove_file(&temp_pointer);
        if let Some(backup) = &pointer_backup {
            let _ = fs::remove_file(backup);
        }
        rollback_target(&target, created_target_dir, &promoted_entries);
        drop(staging_guard);
        return Err(format!("data migration rolled back: {err}"));
    }

    // Staging is now empty/consumed; remove staging folder if still around.
    drop(staging_guard);

    // Phase 3: Clean up migrated top-level entries from source (never touching Preferences/).
    let mut source_cleanup_warnings = Vec::new();
    for name in &top_entries {
        let old_entry = source.join(name);
        let res = match fs::symlink_metadata(&old_entry) {
            Ok(m) if m.is_dir() => fs::remove_dir_all(&old_entry),
            Ok(_) => fs::remove_file(&old_entry),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(e) = res {
            source_cleanup_warnings.push(format!("{}: {e}", name.to_string_lossy()));
        }
    }

    Ok(MigrationReceipt {
        source,
        target,
        files_migrated,
        bytes_migrated,
        pointer_backup,
        source_cleanup_warnings,
        noop: false,
    })
}

fn rollback_target(target: &Path, created_target_dir: bool, promoted_entries: &[PathBuf]) {
    if created_target_dir {
        let _ = fs::remove_dir_all(target);
        return;
    }
    for path in promoted_entries.iter().rev() {
        if let Ok(m) = fs::symlink_metadata(path) {
            if m.is_dir() {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

struct DirCleanupGuard {
    path: Option<PathBuf>,
}
impl DirCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }
    fn disarm(&mut self) {
        self.path = None;
    }
}
impl Drop for DirCleanupGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

struct ManifestEntry {
    rel: PathBuf,
    is_dir: bool,
}

fn scan_tree(path: &Path, rel: &Path, out: &mut Vec<ManifestEntry>) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if reparse(&meta) {
        return Err(format!(
            "data migration refused: reparse entry in source ({})",
            rel.display()
        ));
    }
    if meta.is_dir() {
        out.push(ManifestEntry {
            rel: rel.to_owned(),
            is_dir: true,
        });
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let child_rel = rel.join(entry.file_name());
            scan_tree(&entry.path(), &child_rel, out)?;
        }
        Ok(())
    } else if meta.is_file() {
        out.push(ManifestEntry {
            rel: rel.to_owned(),
            is_dir: false,
        });
        Ok(())
    } else {
        Err(format!(
            "data migration refused: unsupported entry type ({})",
            rel.display()
        ))
    }
}

fn copy_and_hash(src: &Path, dst: &Path) -> Result<(u64, u64), String> {
    let mut input = File::open(src).map_err(|e| format!("open source {}: {e}", src.display()))?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| format!("create staged {}: {e}", dst.display()))?;
    let mut buf = [0u8; 64 * 1024];
    let mut len = 0u64;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        len = len.saturating_add(n as u64);
        for &b in &buf[..n] {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    output.sync_all().map_err(|e| e.to_string())?;
    Ok((len, hash))
}

fn hash_file(path: &Path) -> Result<(u64, u64), String> {
    let mut input = File::open(path).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut len = 0u64;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    loop {
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        len = len.saturating_add(n as u64);
        for &b in &buf[..n] {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    Ok((len, hash))
}

fn read_pointer_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    safe_ancestors(path.parent().ok_or("missing pointer parent")?)?;
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !m.is_file() || reparse(&m) || m.len() > DATA_ROOT_MAX_BYTES as u64 {
        return Err("data-root pointer is not a regular bounded file".into());
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(|e| e.to_string())?;
    if reparse(&f.metadata().map_err(|e| e.to_string())?) {
        return Err("reparse data-root pointer refused".into());
    }
    let mut bytes = Vec::new();
    f.take(DATA_ROOT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > DATA_ROOT_MAX_BYTES {
        return Err("data-root pointer exceeds 4096 bytes".into());
    }
    Ok(Some(bytes))
}

fn decode_record(bytes: &[u8]) -> Result<DataRootRecord, String> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let record: DataRootRecord =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid data-root pointer: {e}"))?;
    if record.schema != DATA_ROOT_SCHEMA {
        return Err("unsupported data-root schema; original preserved".into());
    }
    if !record.active_root.is_empty() {
        validate_local_path(Path::new(&record.active_root))?;
    }
    if !record.previous_root.is_empty() {
        validate_local_path(Path::new(&record.previous_root))?;
    }
    Ok(record)
}

fn encode_record(record: &DataRootRecord) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if bytes.len() > DATA_ROOT_MAX_BYTES {
        return Err("data-root pointer exceeds 4096 bytes".into());
    }
    Ok(bytes)
}

fn normalize_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

fn is_nested_path(ancestor: &Path, candidate: &Path) -> bool {
    let a = normalize_key(ancestor);
    let c = normalize_key(candidate);
    if c.len() <= a.len() || !c.starts_with(&a) {
        return false;
    }
    a.ends_with('\\') || c.as_bytes().get(a.len()) == Some(&b'\\')
}

struct MigrationLock(File);
impl MigrationLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let path = dir.join(".data-migration.lock");
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            if let Ok(m) = fs::symlink_metadata(&path) {
                if reparse(&m) || !m.is_file() {
                    return Err("unsafe data migration lock".into());
                }
            }
            let mut o = File::options();
            o.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                o.share_mode(0).custom_flags(0x00200000);
            }
            match o.open(&path) {
                Ok(f) => {
                    if reparse(&f.metadata().map_err(|e| e.to_string())?) {
                        return Err("unsafe data migration lock".into());
                    }
                    return Ok(Self(f));
                }
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(format!("data migration lock timeout: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}
impl Drop for MigrationLock {
    fn drop(&mut self) {
        let _ = self.0.metadata();
    }
}
