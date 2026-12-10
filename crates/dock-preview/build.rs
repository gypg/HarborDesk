use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
fn main() {
    for p in ["dock.rc", "assets/app.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed={p}");
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let sdk = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap()
        .join("Windows Kits/10/bin");
    let mut kits = fs::read_dir(sdk)
        .expect("Windows 10 SDK is required")
        .flatten()
        .map(|e| e.path())
        .collect::<Vec<_>>();
    kits.sort();
    let rc = kits
        .iter()
        .rev()
        .map(|k| k.join("x64/rc.exe"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("dock.res");
    let ok = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("dock.rc")
        .status()
        .expect("Windows SDK rc.exe");
    assert!(ok.success(), "Dock resources failed to compile");
    println!("cargo:rustc-link-arg-bin=HarborDock={}", out.display());
    println!("cargo:rustc-link-arg-bin=HarborDock=/MANIFEST:NO");
}
