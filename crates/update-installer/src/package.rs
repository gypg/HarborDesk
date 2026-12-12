use crate::*;
use harbor_update_catalog::Offer;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
};

pub const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_EXPANDED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_FILES: usize = 512;

pub(crate) fn allowed(name: &str) -> bool {
    if name.is_empty() || name.len() > 240 || name.contains(['\\', ':', '\0']) {
        return false;
    }
    if name.split('/').any(|p| {
        p.is_empty()
            || p == "."
            || p == ".."
            || p.ends_with(['.', ' '])
            || p.chars().any(|c| c.is_control())
    }) {
        return false;
    }
    if name.split('/').any(|p| {
        let p = p.split('.').next().unwrap_or("").to_ascii_uppercase();
        ["CON", "PRN", "AUX", "NUL"].contains(&p.as_str())
            || (p.starts_with("COM") || p.starts_with("LPT"))
                && p[3..].parse::<u32>().is_ok_and(|n| n <= 9)
    }) {
        return false;
    }
    matches!(
        name,
        "HarborDock.exe"
            | "harbor-update-installer.exe"
            | "LICENSE"
            | "NOTICE.md"
            | "使用说明.md"
            | "docs/verification.json"
            | "desktop/lume/LICENSE"
            | "desktop/lume/SOURCE-REVISION.txt"
            | "desktop/lume/THIRD-PARTY.md"
    ) || name.starts_with("licenses/")
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    pub schema: u32,
    pub directory: PathBuf,
    pub version: String,
    pub commit: String,
    pub archive_sha256: String,
    pub files: BTreeMap<String, String>,
}
impl Prepared {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != 1 || self.files.is_empty() || self.files.len() > MAX_FILES {
            return Err("invalid prepared manifest".into());
        }
        harbor_update_catalog::Version::parse(&self.version).map_err(|e| e.to_string())?;
        safe_directory(&self.directory)?;
        for (name, hash) in &self.files {
            if !allowed(name) || hash_file(&self.directory.join(name))? != *hash {
                return Err(format!("staged content changed: {name}"));
            }
        }
        for required in [
            "HarborDock.exe",
            "LICENSE",
            "NOTICE.md",
            "docs/verification.json",
        ] {
            if !self.files.contains_key(required) {
                return Err(format!("missing {required}"));
            }
        }
        verify_pe(&self.directory.join("HarborDock.exe"))?;
        let proof: serde_json::Value = read_json(&self.directory.join("docs/verification.json"))?;
        if proof.get("version").and_then(|v| v.as_str())
            != Some(format!("HarborDesk Dock {}", self.version).as_str())
            || proof.get("binary_sha256").and_then(|v| v.as_str())
                != self.files.get("HarborDock.exe").map(|s| s.as_str())
        {
            return Err("portable proof version/binary identity mismatch".into());
        }
        Ok(())
    }
    pub fn remove_owned_stage(&self) -> Result<(), String> {
        safe_directory(&self.directory)?;
        if !self
            .directory
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("HarborUpdate-stage-"))
        {
            return Err("stage identity refused".into());
        }
        // Inspect all descendants before removal. No arbitrary install/profile tree.
        fn inspect(p: &Path) -> Result<(), String> {
            for e in fs::read_dir(p).map_err(|e| e.to_string())? {
                let e = e.map_err(|e| e.to_string())?;
                let m = fs::symlink_metadata(e.path()).map_err(|e| e.to_string())?;
                if reparse(&m) {
                    return Err("stage reparse refused".into());
                }
                if m.is_dir() {
                    inspect(&e.path())?;
                }
            }
            Ok(())
        }
        inspect(&self.directory)?;
        fs::remove_dir_all(&self.directory).map_err(|e| e.to_string())
    }
}

pub fn verify_pe(path: &Path) -> Result<(), String> {
    use std::io::{Seek, SeekFrom};
    let mut f = regular_read(path)?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; 64];
    f.read_exact(&mut head).map_err(|_| "truncated PE header")?;
    if &head[..2] != b"MZ" {
        return Err("payload is not PE".into());
    }
    let offset = u32::from_le_bytes(head[60..64].try_into().unwrap()) as u64;
    if offset < 64 || offset + 26 > len {
        return Err("invalid PE offset".into());
    }
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut pe = [0u8; 26];
    f.read_exact(&mut pe).map_err(|e| e.to_string())?;
    if &pe[..4] != b"PE\0\0"
        || u16::from_le_bytes([pe[4], pe[5]]) != 0x8664
        || u16::from_le_bytes([pe[24], pe[25]]) != 0x20b
        || u16::from_le_bytes([pe[22], pe[23]]) & 0x2000 != 0
    {
        return Err("payload must be executable Windows x64 PE32+".into());
    }
    Ok(())
}

pub fn prepare(archive: &Path, offer: &Offer, cache: &Path) -> Result<Prepared, String> {
    safe_directory(cache)?;
    let locked = regular_read(archive)?;
    if locked.metadata().map_err(|e| e.to_string())?.len() > MAX_PACKAGE_BYTES {
        return Err("package exceeds 256 MiB".into());
    }
    // The archive handle denies writes/deletes through parsing and extraction.
    if hash_file(archive)? != offer.portable().sha256() {
        return Err("package SHA-256 mismatch".into());
    }
    let directory = cache.join(format!("HarborUpdate-stage-{}", nonce()));
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut zip = zip::ZipArchive::new(locked).map_err(|e| format!("ZIP: {e}"))?;
        if zip.len() == 0
            || zip.len() > MAX_FILES
            || zip.comment() != offer.artifact_commit().as_bytes()
        {
            return Err("ZIP count/commit identity mismatch".into());
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        let mut files = BTreeMap::new();
        for i in 0..zip.len() {
            let mut item = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = item.name().to_owned();
            if !allowed(&name)
                || !names.insert(name.to_lowercase())
                || item.is_dir()
                || item.encrypted()
                || item
                    .unix_mode()
                    .is_some_and(|m| m & 0o170000 != 0 && m & 0o170000 != 0o100000)
            {
                return Err(format!("unsupported/duplicate package entry: {name}"));
            }
            total = total
                .checked_add(item.size())
                .ok_or("expanded size overflow")?;
            if total > MAX_EXPANDED_BYTES
                || (name != "HarborDock.exe"
                    && name != "harbor-update-installer.exe"
                    && item.size() > 8 * 1024 * 1024)
            {
                return Err("expanded content exceeds bound".into());
            }
            let dest = make_parents(&directory, &name)?;
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
                .map_err(|e| e.to_string())?;
            let expected = item.size();
            let mut read = 0u64;
            let mut buf = [0u8; 65536];
            loop {
                let n = item
                    .read(&mut buf)
                    .map_err(|e| format!("ZIP integrity: {e}"))?;
                if n == 0 {
                    break;
                }
                read += n as u64;
                if read > expected {
                    return Err("ZIP content overrun".into());
                }
                out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
            if read != expected {
                return Err("ZIP truncated".into());
            }
            out.sync_all().map_err(|e| e.to_string())?;
            drop(out);
            files.insert(name, hash_file(&dest)?);
        }
        let prepared = Prepared {
            schema: 1,
            directory: directory.clone(),
            version: offer.version().to_string(),
            commit: offer.artifact_commit().into(),
            archive_sha256: offer.portable().sha256().into(),
            files,
        };
        prepared.validate()?;
        if prepared.files.contains_key("harbor-update-installer.exe") {
            verify_pe(&directory.join("harbor-update-installer.exe"))?;
        }
        atomic_json(&directory.join("prepared.json"), &prepared)?;
        Ok(prepared)
    })();
    if result.is_err() {
        let cleanup = Prepared {
            schema: 1,
            directory,
            version: String::new(),
            commit: String::new(),
            archive_sha256: String::new(),
            files: BTreeMap::new(),
        }
        .remove_owned_stage();
        if let Err(e) = cleanup {
            return Err(format!(
                "{}; stage cleanup failed: {e}",
                result.unwrap_err()
            ));
        }
    }
    result
}
