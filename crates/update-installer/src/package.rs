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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    UnsignedSha256Verified,
    AuthenticodeVerified,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureStatus>,
}
impl Prepared {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_and_inspect().map(|_| ())
    }
    fn validate_and_inspect(&self) -> Result<SignatureStatus, String> {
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
        let dock_path = self.directory.join("HarborDock.exe");
        verify_pe(&dock_path)?;
        let actual_sig = verify_pe_signature(&dock_path)?;
        if let Some(expected_sig) = self.signature {
            if actual_sig != expected_sig {
                return Err("staged executable signature status changed".into());
            }
        }
        if self.files.contains_key("harbor-update-installer.exe") {
            let helper_path = self.directory.join("harbor-update-installer.exe");
            verify_pe(&helper_path)?;
            verify_pe_signature(&helper_path)?;
        }
        let proof: serde_json::Value = read_json(&self.directory.join("docs/verification.json"))?;
        if proof.get("version").and_then(|v| v.as_str())
            != Some(format!("HarborDesk Dock {}", self.version).as_str())
            || proof.get("binary_sha256").and_then(|v| v.as_str())
                != self.files.get("HarborDock.exe").map(|s| s.as_str())
        {
            return Err("portable proof version/binary identity mismatch".into());
        }
        Ok(actual_sig)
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

/// Inspects the PE32+ security data directory. Unsigned portable builds pass
/// when covered by commit-pinned SHA-256 and verification proof; any embedded
/// Authenticode directory must be structurally valid and pass WinVerifyTrust.
pub fn verify_pe_signature(path: &Path) -> Result<SignatureStatus, String> {
    use std::io::{Seek, SeekFrom};
    verify_pe(path)?;
    let mut f = regular_read(path)?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; 64];
    f.read_exact(&mut head).map_err(|_| "truncated PE header")?;
    let offset = u32::from_le_bytes(head[60..64].try_into().unwrap()) as u64;
    f.seek(SeekFrom::Start(offset + 20))
        .map_err(|e| e.to_string())?;
    let mut opt_size_bytes = [0u8; 2];
    f.read_exact(&mut opt_size_bytes)
        .map_err(|e| e.to_string())?;
    let opt_size = u64::from(u16::from_le_bytes(opt_size_bytes));
    if offset + 24 + opt_size > len {
        return Err("PE optional header exceeds file bounds".into());
    }
    // In PE32+, NumberOfRvaAndSizes sits at optional header + 108 (offset + 132),
    // and IMAGE_DIRECTORY_ENTRY_SECURITY (index 4) sits at optional header + 144 (offset + 168).
    if opt_size < 152 {
        return Ok(SignatureStatus::UnsignedSha256Verified);
    }
    f.seek(SeekFrom::Start(offset + 132))
        .map_err(|e| e.to_string())?;
    let mut count_bytes = [0u8; 4];
    f.read_exact(&mut count_bytes).map_err(|e| e.to_string())?;
    let rva_count = u32::from_le_bytes(count_bytes);
    if rva_count <= 4 {
        return Ok(SignatureStatus::UnsignedSha256Verified);
    }
    f.seek(SeekFrom::Start(offset + 168))
        .map_err(|e| e.to_string())?;
    let mut sec = [0u8; 8];
    f.read_exact(&mut sec).map_err(|e| e.to_string())?;
    let sec_offset = u64::from(u32::from_le_bytes(sec[0..4].try_into().unwrap()));
    let sec_size = u64::from(u32::from_le_bytes(sec[4..8].try_into().unwrap()));
    if sec_offset == 0 && sec_size == 0 {
        return Ok(SignatureStatus::UnsignedSha256Verified);
    }
    if sec_offset == 0
        || sec_size < 8
        || sec_offset
            .checked_add(sec_size)
            .is_none_or(|end| end > len)
    {
        return Err("PE Authenticode security directory is malformed".into());
    }
    drop(f);
    verify_winverifytrust(path)?;
    Ok(SignatureStatus::AuthenticodeVerified)
}

#[cfg(windows)]
fn verify_winverifytrust(path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }
    #[repr(C)]
    struct WinTrustFileInfo {
        cb_struct: u32,
        pcwsz_file_path: *const u16,
        h_file: isize,
        pg_known_subject: *const Guid,
    }
    #[repr(C)]
    struct WinTrustData {
        cb_struct: u32,
        p_policy_callback_data: *mut c_void,
        p_sip_client_data: *mut c_void,
        dw_ui_choice: u32,
        fdw_revocation_checks: u32,
        dw_union_choice: u32,
        p_file: *mut WinTrustFileInfo,
        dw_state_action: u32,
        h_wvt_state_data: isize,
        pwsz_url_reference: *const u16,
        dw_prov_flags: u32,
        dw_ui_context: u32,
        p_signature_settings: *mut c_void,
    }
    #[link(name = "wintrust")]
    extern "system" {
        fn WinVerifyTrust(hwnd: isize, pg_action_id: *mut Guid, p_wvt_data: *mut c_void) -> i32;
    }

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;

    let mut action = Guid {
        data1: 0x00aa_c56b,
        data2: 0xcd44,
        data3: 0x11d0,
        data4: [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file_info = WinTrustFileInfo {
        cb_struct: std::mem::size_of::<WinTrustFileInfo>() as u32,
        pcwsz_file_path: wide.as_ptr(),
        h_file: 0,
        pg_known_subject: null(),
    };
    let mut data = WinTrustData {
        cb_struct: std::mem::size_of::<WinTrustData>() as u32,
        p_policy_callback_data: null_mut(),
        p_sip_client_data: null_mut(),
        dw_ui_choice: WTD_UI_NONE,
        fdw_revocation_checks: WTD_REVOKE_NONE,
        dw_union_choice: WTD_CHOICE_FILE,
        p_file: &mut file_info,
        dw_state_action: WTD_STATEACTION_VERIFY,
        h_wvt_state_data: 0,
        pwsz_url_reference: null(),
        dw_prov_flags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        dw_ui_context: 0,
        p_signature_settings: null_mut(),
    };
    let status = unsafe { WinVerifyTrust(-1isize, &mut action, (&mut data as *mut WinTrustData).cast()) };
    data.dw_state_action = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(-1isize, &mut action, (&mut data as *mut WinTrustData).cast());
    }
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "PE Authenticode signature verification failed (0x{:08x})",
            status as u32
        ))
    }
}

#[cfg(not(windows))]
fn verify_winverifytrust(_path: &Path) -> Result<(), String> {
    Err("Authenticode verification requires Windows".into())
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
        let mut prepared = Prepared {
            schema: 1,
            directory: directory.clone(),
            version: offer.version().to_string(),
            commit: offer.artifact_commit().into(),
            archive_sha256: offer.portable().sha256().into(),
            files,
            signature: None,
        };
        let dock_sig = prepared.validate_and_inspect()?;
        prepared.signature = Some(dock_sig);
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
            signature: None,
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
