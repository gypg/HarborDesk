//! Private process-boundary recovery fixture. Every output path is explicit.
use harbor_widget_style::{Bounds, Kind, Material, Store};
use std::{
    fs::{self, OpenOptions},
    path::Path,
    time::{Duration, Instant},
};
fn wait(path: &Path) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(30);
    while !path.exists() {
        if Instant::now() > until {
            return Err("process fixture gate timeout".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [command, directory, tag] = args.as_slice() else {
        return Err("usage: style42-store save|read|stale|hold-lock ABSOLUTE_DIR TAG".into());
    };
    let dir = Path::new(directory);
    if !dir.is_absolute() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("invalid fixture directory or tag".into());
    }
    if !matches!(command.as_str(), "save" | "read" | "stale" | "hold-lock") {
        return Err("unknown fixture command".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if command == "hold-lock" {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(dir.join(".widget-style.writer"))
            .map_err(|e| e.to_string())?;
        file.try_lock().map_err(|e| e.to_string())?;
        fs::write(dir.join(format!("{tag}.ready")), b"locked").map_err(|e| e.to_string())?;
        wait(&dir.join(format!("{tag}.release")))?;
        return Ok(());
    }
    let mut store = Store::open_in(dir, Kind::Calendar)?;
    if command == "read" {
        let p = store.preferences();
        if !p.enabled
            || !p.placed
            || p.bounds.x != -240
            || p.appearances
                .iter()
                .enumerate()
                .any(|(i, a)| a.material != Material::ALL[i % 4])
        {
            return Err("cross-process preferences differ".into());
        }
        println!("restored eight profiles, enabled/placed and negative position");
        return Ok(());
    }
    if command == "stale" {
        let p = store.preferences().clone();
        fs::write(dir.join(format!("{tag}.ready")), b"snapshot-open").map_err(|e| e.to_string())?;
        wait(&dir.join(format!("{tag}.release")))?;
        if store.save(&p).is_ok() {
            return Err("stale process replaced new snapshot".into());
        }
        println!("stale same-value writer rejected");
        return Ok(());
    }
    let mut p = store.preferences().clone();
    p.enabled = true;
    p.placed = true;
    p.bounds = Bounds {
        x: -240,
        y: 80,
        width: 720,
        height: 480,
        dpi: 144,
    };
    for (i, a) in p.appearances.iter_mut().enumerate() {
        a.material = Material::ALL[i % 4];
        a.panel_color =
            (tag.bytes().fold(0u32, |s, b| s.wrapping_add(b as u32)) * 0x101 + i as u32) & 0xffffff;
    }
    store.save(&p)?;
    println!("saved {tag}");
    Ok(())
}
fn main() {
    match run() {
        Ok(()) => println!("style42-store PASS"),
        Err(e) => {
            eprintln!("style42-store FAIL: {e}");
            std::process::exit(1);
        }
    }
}
