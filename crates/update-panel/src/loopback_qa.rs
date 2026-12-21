//! Compiled only with qa-loopback. Production offers cannot select this port.
use crate::{
    download::{download_prepare, Downloader},
    FetchContext, Offer,
};
use std::sync::atomic::AtomicU64;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};
pub fn actual_package(archive: &Path, root: &Path) -> Result<serde_json::Value, String> {
    harbor_update_installer::safe_directory(root)?;
    let bytes = fs::read(archive).map_err(|e| e.to_string())?;
    let hash = harbor_update_installer::hash_bytes(&bytes);
    let text = format!(
        r#"{{"schema":1,"repository":"gypg/HarborDesk","channel":"candidate","version":"0.6.0-preview.51","artifact_commit":"{}","portable_sha256":"{hash}","source_sha256":"{}"}}"#,
        "a".repeat(40),
        "b".repeat(64)
    );
    let offer = match harbor_update_catalog::evaluate(text.as_bytes(), "0.6.0-preview.50")
        .map_err(|e| e.to_string())?
    {
        crate::Assessment::Newer(o) => o,
        _ => return Err("no offer".into()),
    };
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .map_err(|e| e.to_string())?;
                    stream
                        .set_write_timeout(Some(Duration::from_secs(20)))
                        .map_err(|e| e.to_string())?;
                    let mut request = [0; 4096];
                    stream.read(&mut request).map_err(|e| e.to_string())?;
                    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/zip\r\nConnection: close\r\n\r\n",bytes.len()).as_bytes()).map_err(|e|e.to_string())?;
                    stream.write_all(&bytes).map_err(|e| e.to_string())?;
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() > deadline {
                        return Err("loopback accept timeout".into());
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    });
    struct Local(u16);
    impl Downloader for Local {
        fn transfer(
            &self,
            _: &Offer,
            c: &FetchContext,
            s: &mut dyn FnMut(&[u8]) -> Result<(), String>,
        ) -> Result<u64, String> {
            crate::http::loopback(self.0, c, s)
        }
    }
    let progress = AtomicU64::new(0);
    let started = Instant::now();
    let downloaded = download_prepare(
        &offer,
        root,
        &FetchContext::new(Duration::from_secs(60)),
        &Local(port),
        &progress,
    );
    let server = worker.join().map_err(|_| "loopback server panic")?;
    server?;
    let prepared = downloaded?;
    prepared.validate()?;
    let binary = harbor_update_installer::hash_file(&prepared.directory.join("HarborDock.exe"))?;
    let receipt = serde_json::json!({"status":"PASS","transport":"actual async WinHTTP over 127.0.0.1","archive_sha256":hash,"received":progress.load(std::sync::atomic::Ordering::Acquire),"prepared_binary_sha256":binary,"version":prepared.version,"elapsed_seconds":started.elapsed().as_secs_f64(),"content_and_hash_verified":true,"server_joined":true});
    prepared.remove_owned_stage()?;
    Ok(receipt)
}
