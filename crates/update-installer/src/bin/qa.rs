//! Real product payload QA. Inputs are read-only; every swap is inside a new
//! owned directory below the supplied QA output root.
use harbor_update_installer::*;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
fn offer(hash: &str) -> harbor_update_catalog::Offer {
    let text = format!(
        r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.49","artifact_commit":"{}","portable_sha256":"{hash}","source_sha256":"{}"}}"#,
        "a".repeat(40),
        "b".repeat(64)
    );
    match harbor_update_catalog::evaluate(text.as_bytes(), "0.6.0-preview.48").unwrap() {
        harbor_update_catalog::Assessment::Newer(o) => o,
        _ => unreachable!(),
    }
}
fn make_package(new: &Path, root: &Path) -> Result<Prepared, String> {
    let archive = root.join("controlled49.zip");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&archive)
        .map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    zip.set_comment("a".repeat(40));
    let proof=serde_json::to_vec(&serde_json::json!({"version":"HarborDesk Dock 0.6.0-preview.49","binary_sha256":hash_file(new)?})).unwrap();
    let entries = BTreeMap::from([
        ("HarborDock.exe", fs::read(new).map_err(|e| e.to_string())?),
        (
            "LICENSE",
            b"QA copies the actual product payload; not a published distribution".to_vec(),
        ),
        ("NOTICE.md", b"Controlled local installation QA".to_vec()),
        ("docs/verification.json", proof),
    ]);
    for (name, bytes) in entries {
        zip.start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.finish()
        .map_err(|e| e.to_string())?
        .sync_all()
        .map_err(|e| e.to_string())?;
    prepare(&archive, &offer(&hash_file(&archive)?), root)
}
fn snapshot(root: &Path) -> Result<BTreeMap<String, String>, String> {
    fn walk(root: &Path, p: &Path, map: &mut BTreeMap<String, String>) -> Result<(), String> {
        for e in fs::read_dir(p).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            if e.file_type().map_err(|e| e.to_string())?.is_dir() {
                walk(root, &e.path(), map)?;
            } else {
                map.insert(
                    e.path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    hash_file(&e.path())?,
                );
            }
        }
        Ok(())
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map)?;
    Ok(map)
}
#[cfg(windows)]
fn run() -> Result<(), String> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 3 {
        return Err("update-installer-qa OLD48 NEW49 QA_OUTPUT".into());
    }
    safe_directory(&args[2])?;
    let root = args[2].join(format!("installation-{}", nonce()));
    fs::create_dir(&root).map_err(|e| e.to_string())?;
    let install = root.join("installed");
    fs::create_dir(&install).map_err(|e| e.to_string())?;
    let profile = install.join("profile");
    fs::create_dir(&profile).map_err(|e| e.to_string())?;
    fs::write(
        profile.join("future.json"),
        b"{\"schema\":999,\"personal\":\"owned QA sentinel\"}",
    )
    .map_err(|e| e.to_string())?;
    fs::write(install.join("neighbor.bin"), b"neighbor-preserved").map_err(|e| e.to_string())?;
    fs::write(
        install.join("LICENSE"),
        b"old license must return on rollback",
    )
    .map_err(|e| e.to_string())?;
    let target = install.join("HarborDock.exe");
    fs::copy(&args[0], &target).map_err(|e| e.to_string())?;
    let profile_before = snapshot(&profile)?;
    let neighbor = hash_file(&install.join("neighbor.bin"))?;
    println!("actual install: probing owned .48 copy");
    let old_probe = probe(
        &target,
        "0.6.0-preview.48",
        std::time::Duration::from_secs(8),
    )?;
    println!("actual install: creating controlled package from actual .49 bytes");
    let prepared = make_package(&args[1], &root)?;
    println!("actual install: probing staged .49 copy");
    let new_probe = probe(
        &prepared.directory.join("HarborDock.exe"),
        "0.6.0-preview.49",
        std::time::Duration::from_secs(8),
    )?;
    println!("actual install: executing successful transaction");
    let success = execute(&InstallPlan::new(&target, prepared.clone())?, |_| Ok(()))?;
    if success.status != "installed" {
        return Err(format!("actual install failed: {success:?}"));
    }
    if hash_file(&target)? != hash_file(&args[1])?
        || success.backup_sha256.as_deref() != Some(hash_file(&args[0])?.as_str())
    {
        return Err("success bytes/old backup mismatch".into());
    }
    // Restore the owned installation to .48 before testing a post-swap fault.
    fs::copy(success.transaction.join("backup/HarborDock.exe"), &target)
        .map_err(|e| e.to_string())?;
    fs::write(
        install.join("LICENSE"),
        b"old license must return on rollback",
    )
    .map_err(|e| e.to_string())?;
    let old_license = hash_file(&install.join("LICENSE"))?;
    println!("actual install: executing post-probe health failure and rollback");
    let failure = execute(&InstallPlan::new(&target, prepared.clone())?, |_| {
        Err("QA injected health failure after actual .49 version probe".into())
    })?;
    if failure.status != "rolled_back"
        || hash_file(&target)? != hash_file(&args[0])?
        || hash_file(&install.join("LICENSE"))? != old_license
    {
        return Err(format!("actual rollback failed: {failure:?}"));
    }
    let restored_probe = probe(
        &target,
        "0.6.0-preview.48",
        std::time::Duration::from_secs(8),
    )?;
    // A real Windows sharing violation must restore earlier replaced metadata.
    let locked = regular_read(&target)?;
    println!("actual install: executing actual sharing violation and rollback");
    let locked_failure = execute(&InstallPlan::new(&target, prepared.clone())?, |_| Ok(()))?;
    drop(locked);
    if locked_failure.status != "rolled_back"
        || hash_file(&target)? != hash_file(&args[0])?
        || hash_file(&install.join("LICENSE"))? != old_license
    {
        return Err(format!(
            "sharing violation rollback failed: {locked_failure:?}"
        ));
    }
    // Recover a persisted write-ahead journal representing an interrupted swap.
    let mut interrupted: Journal = read_json(&success.transaction.join("journal.json"))?;
    interrupted.state = "applying".into();
    // Bring the exact candidate bytes back, then exercise the real recovery API.
    for step in &interrupted.steps {
        fs::copy(
            prepared.directory.join(&step.name),
            install.join(&step.name),
        )
        .map_err(|e| e.to_string())?;
    }
    atomic_json(&success.transaction.join("journal.json"), &interrupted)?;
    println!("actual install: recovering interrupted write-ahead transaction");
    recover(&success.transaction.join("journal.json"))?;
    if hash_file(&target)? != hash_file(&args[0])? {
        return Err("interrupted transaction did not restore old binary".into());
    }
    if snapshot(&profile)? != profile_before
        || hash_file(&install.join("neighbor.bin"))? != neighbor
    {
        return Err("profile or adjacent file changed".into());
    }
    atomic_json(
        &root.join("helper-plan.json"),
        &InstallPlan::new(&target, prepared.clone())?,
    )?;
    let summary = serde_json::json!({"status":"PASS","kind":"actual_product48_to49_controlled_package","root":root,"inputs":{"old":args[0],"old_sha256":hash_file(&args[0])?,"new":args[1],"new_sha256":hash_file(&args[1])?},"old_probe":old_probe,"new_probe":new_probe,"install":success,"health_failure":failure,"sharing_violation":locked_failure,"interrupted_recovery":"rolled_back","restored_probe":restored_probe,"profile_preserved":true,"neighbor_preserved":true,"old_binary_retained":true,"public_https":"pending","clean_win11":"pending"});
    atomic_json(&root.join("actual-install.json"), &summary)?;
    println!("{}", serde_json::to_string(&summary).unwrap());
    Ok(())
}
#[cfg(not(windows))]
fn run() -> Result<(), String> {
    Err("Windows required".into())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
