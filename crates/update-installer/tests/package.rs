use harbor_update_installer::*;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("HarborInstaller-{}", nonce()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn offer(hash: &str) -> harbor_update_catalog::Offer {
    match harbor_update_catalog::evaluate(format!(r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.39","artifact_commit":"{}","portable_sha256":"{hash}","source_sha256":"{}"}}"#,"a".repeat(40),"b".repeat(64)).as_bytes(),"0.6.0-preview.38").unwrap(){harbor_update_catalog::Assessment::Newer(o)=>o,_=>panic!()}
}
fn zip(root: &Path, names: &[&str], comment: &str) -> PathBuf {
    let path = root.join("test.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    w.set_comment(comment);
    for n in names {
        w.start_file(*n, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"malformed payload").unwrap();
    }
    w.finish().unwrap();
    path
}
#[test]
fn hash_mismatch_has_no_stage_side_effect() {
    let t = Tree::new();
    let path = zip(&t.0, &["HarborDock.exe"], &"a".repeat(40));
    assert!(prepare(&path, &offer(&"f".repeat(64)), &t.0)
        .unwrap_err()
        .contains("SHA-256"));
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
}
#[test]
fn rejects_traversal_profile_and_nonportable_entries() {
    for n in [
        "../escape.exe",
        "/absolute",
        "profile/settings.json",
        "harbordock.exe",
        "docs/../HarborDock.exe",
        "licenses/NUL.txt",
        "licenses/file.",
        "licenses/a:b",
        "licenses/a\\b",
    ] {
        let t = Tree::new();
        let p = zip(&t.0, &[n], &"a".repeat(40));
        let e = prepare(&p, &offer(&hash_file(&p).unwrap()), &t.0).unwrap_err();
        assert!(e.contains("entry"), "{n}: {e}");
        assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
    }
}
#[test]
fn rejects_commit_and_missing_required_content() {
    let t = Tree::new();
    let p = zip(&t.0, &["LICENSE"], "wrong");
    assert!(prepare(&p, &offer(&hash_file(&p).unwrap()), &t.0)
        .unwrap_err()
        .contains("commit"));
    fs::remove_file(p).unwrap();
    let p = zip(&t.0, &["LICENSE"], &"a".repeat(40));
    assert!(prepare(&p, &offer(&hash_file(&p).unwrap()), &t.0)
        .unwrap_err()
        .contains("missing"));
}
#[test]
fn corrupt_archive_and_nonpe_are_refused() {
    let t = Tree::new();
    let p = t.0.join("bad.zip");
    fs::write(&p, b"not zip").unwrap();
    assert!(prepare(&p, &offer(&hash_file(&p).unwrap()), &t.0)
        .unwrap_err()
        .contains("ZIP"));
}

#[test]
fn rejects_case_aliases_and_nonpe_even_with_matching_proof() {
    let t = Tree::new();
    let path = zip(&t.0, &["licenses/a.txt", "licenses/A.txt"], &"a".repeat(40));
    assert!(prepare(&path, &offer(&hash_file(&path).unwrap()), &t.0)
        .unwrap_err()
        .contains("duplicate"));
    fs::remove_file(path).unwrap();
    let path = t.0.join("invalid-pe.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    w.set_comment("a".repeat(40));
    let proof=serde_json::to_vec(&serde_json::json!({"version":"HarborDesk Dock 0.6.0-preview.39","binary_sha256":hash_bytes(b"MZ not a valid PE")})).unwrap();
    for (name, bytes) in [
        ("HarborDock.exe", b"MZ not a valid PE".as_slice()),
        ("LICENSE", b"license"),
        ("NOTICE.md", b"notice"),
        ("docs/verification.json", proof.as_slice()),
    ] {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap();
    assert!(prepare(&path, &offer(&hash_file(&path).unwrap()), &t.0)
        .unwrap_err()
        .contains("PE"));
}

#[cfg(windows)]
#[test]
fn parent_identity_refuses_self_and_unrelated_process() {
    let mut parent = ParentIdentity::current().unwrap();
    assert!(VerifiedParent::open(&parent).is_err());
    parent.pid = 0;
    assert!(VerifiedParent::open(&parent).is_err());
}
#[test]
fn recovery_rejects_profile_paths_without_mutation() {
    let t = Tree::new();
    let dir = t.0.join(".harbor-update-test");
    fs::create_dir(&dir).unwrap();
    let sentinel = t.0.join("profile.txt");
    fs::write(&sentinel, b"keep").unwrap();
    let journal = Journal {
        schema: 1,
        root: t.0.clone(),
        directory: dir.clone(),
        state: "applying".into(),
        steps: vec![Step {
            name: "profile.txt".into(),
            old_sha256: None,
            new_sha256: "a".repeat(64),
            intent: true,
        }],
    };
    let path = dir.join("journal.json");
    atomic_json(&path, &journal).unwrap();
    assert!(recover(&path).is_err());
    assert_eq!(fs::read(sentinel).unwrap(), b"keep");
}
#[test]
fn recovery_refuses_external_changes_and_keeps_backup() {
    let t = Tree::new();
    let dir = t.0.join(".harbor-update-test");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("backup")).unwrap();
    fs::write(dir.join("backup/HarborDock.exe"), b"old").unwrap();
    fs::write(t.0.join("HarborDock.exe"), b"external").unwrap();
    let journal = Journal {
        schema: 1,
        root: t.0.clone(),
        directory: dir.clone(),
        state: "applying".into(),
        steps: vec![Step {
            name: "HarborDock.exe".into(),
            old_sha256: Some(hash_bytes(b"old")),
            new_sha256: hash_bytes(b"new"),
            intent: true,
        }],
    };
    let path = dir.join("journal.json");
    atomic_json(&path, &journal).unwrap();
    assert!(recover(&path).unwrap_err().contains("externally"));
    assert_eq!(fs::read(t.0.join("HarborDock.exe")).unwrap(), b"external");
    assert_eq!(fs::read(dir.join("backup/HarborDock.exe")).unwrap(), b"old");
}
#[test]
fn write_ahead_intent_recovers_existing_and_new_file() {
    let t = Tree::new();
    let dir = t.0.join(".harbor-update-test");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(dir.join("backup")).unwrap();
    fs::write(dir.join("backup/HarborDock.exe"), b"old").unwrap();
    fs::write(t.0.join("HarborDock.exe"), b"new").unwrap();
    fs::write(t.0.join("NOTICE.md"), b"added").unwrap();
    let journal = Journal {
        schema: 1,
        root: t.0.clone(),
        directory: dir.clone(),
        state: "applying".into(),
        steps: vec![
            Step {
                name: "HarborDock.exe".into(),
                old_sha256: Some(hash_bytes(b"old")),
                new_sha256: hash_bytes(b"new"),
                intent: true,
            },
            Step {
                name: "NOTICE.md".into(),
                old_sha256: None,
                new_sha256: hash_bytes(b"added"),
                intent: true,
            },
        ],
    };
    let path = dir.join("journal.json");
    atomic_json(&path, &journal).unwrap();
    recover(&path).unwrap();
    recover(&path).unwrap();
    assert_eq!(fs::read(t.0.join("HarborDock.exe")).unwrap(), b"old");
    assert!(!t.0.join("NOTICE.md").exists());
    assert!(!t.0.join(".harbor-update.lock").exists());
}

fn minimal_x64_pe(security_dir: Option<(u32, u32)>, trailing: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x200];
    bytes[0..2].copy_from_slice(b"MZ");
    let pe_offset: u32 = 0x80;
    bytes[60..64].copy_from_slice(&pe_offset.to_le_bytes());
    let off = pe_offset as usize;
    bytes[off..off + 4].copy_from_slice(b"PE\0\0");
    // Machine = AMD64 (0x8664)
    bytes[off + 4..off + 6].copy_from_slice(&0x8664u16.to_le_bytes());
    // SizeOfOptionalHeader = 240 (0xF0)
    bytes[off + 20..off + 22].copy_from_slice(&240u16.to_le_bytes());
    // Characteristics = executable image (0x0002), not DLL
    bytes[off + 22..off + 24].copy_from_slice(&0x0002u16.to_le_bytes());
    // Optional header magic = PE32+ (0x20b)
    bytes[off + 24..off + 26].copy_from_slice(&0x20bu16.to_le_bytes());
    // NumberOfRvaAndSizes = 16
    bytes[off + 132..off + 136].copy_from_slice(&16u32.to_le_bytes());
    if let Some((sec_off, sec_size)) = security_dir {
        bytes[off + 168..off + 172].copy_from_slice(&sec_off.to_le_bytes());
        bytes[off + 172..off + 176].copy_from_slice(&sec_size.to_le_bytes());
    }
    bytes.extend_from_slice(trailing);
    bytes
}

#[test]
fn pe_signature_allows_unsigned_and_rejects_malformed_or_forged_security_directory() {
    let t = Tree::new();
    let unsigned = t.0.join("unsigned.exe");
    fs::write(&unsigned, minimal_x64_pe(None, &[])).unwrap();
    assert_eq!(
        verify_pe_signature(&unsigned).unwrap(),
        SignatureStatus::UnsignedSha256Verified
    );

    let oob = t.0.join("oob-sec.exe");
    fs::write(&oob, minimal_x64_pe(Some((0x200, 64)), &[])).unwrap();
    let err = verify_pe_signature(&oob).unwrap_err();
    assert!(err.contains("malformed"), "unexpected error: {err}");

    let forged = t.0.join("forged-sec.exe");
    fs::write(&forged, minimal_x64_pe(Some((0x200, 32)), &[0xAA; 32])).unwrap();
    let err = verify_pe_signature(&forged).unwrap_err();
    assert!(
        err.contains("Authenticode") || err.contains("signature"),
        "unexpected forged signature error: {err}"
    );
}

#[test]
fn concurrent_install_lock_conflicts_without_mutating_target_or_profile() {
    let t = Tree::new();
    let install = t.0.join("install");
    fs::create_dir(&install).unwrap();
    let profile = install.join("profile.json");
    fs::write(&profile, b"{\"keep\":true}").unwrap();
    let target = install.join("HarborDock.exe");
    let old_pe = minimal_x64_pe(None, b"old-build");
    let new_pe = minimal_x64_pe(None, b"new-build");
    fs::write(&target, &old_pe).unwrap();

    // Build a valid staged package
    let archive = t.0.join("cand.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    w.set_comment("a".repeat(40));
    let proof = serde_json::to_vec(&serde_json::json!({
        "version": "HarborDesk Dock 0.6.0-preview.39",
        "binary_sha256": hash_bytes(&new_pe),
    }))
    .unwrap();
    for (name, data) in [
        ("HarborDock.exe", new_pe.as_slice()),
        ("LICENSE", b"lic".as_slice()),
        ("NOTICE.md", b"notice".as_slice()),
        ("docs/verification.json", proof.as_slice()),
    ] {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
    let prepared = prepare(&archive, &offer(&hash_file(&archive).unwrap()), &t.0).unwrap();
    assert_eq!(
        prepared.signature,
        Some(SignatureStatus::UnsignedSha256Verified)
    );
    let plan = InstallPlan::new(&target, prepared).unwrap();

    // Simulate another active installer holding the lock file
    let lock_path = install.join(".harbor-update.lock");
    let _active_lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .unwrap();

    let err = execute(&plan, |_| Ok(())).unwrap_err();
    assert!(err.contains("locked"), "expected lock conflict: {err}");
    assert_eq!(fs::read(&target).unwrap(), old_pe);
    assert_eq!(fs::read(&profile).unwrap(), b"{\"keep\":true}");
}
