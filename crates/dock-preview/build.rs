use std::{env, fs, path::PathBuf, process::Command};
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
    // `--version`, Explorer's file properties and the Win32 manifest must all
    // identify the very same candidate. Generate both resources from Cargo.
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let pre = env::var("CARGO_PKG_VERSION_PRE").unwrap();
    let fourth = if pre.is_empty() {
        0
    } else {
        pre.strip_prefix("preview.")
            .and_then(|s| s.parse::<u16>().ok())
            .expect("expected preview.N")
    };
    let mut fields = ["MAJOR", "MINOR", "PATCH"]
        .map(|k| {
            env::var(format!("CARGO_PKG_VERSION_{k}"))
                .unwrap()
                .parse::<u16>()
                .unwrap()
                .to_string()
        })
        .to_vec();
    fields.push(fourth.to_string());
    let rc_text = fs::read_to_string("dock.rc")
        .unwrap()
        .replace("@VERSION4@", &fields.join(","))
        .replace("@VERSION@", &version);
    let manifest = fs::read_to_string("app.manifest")
        .unwrap()
        .replace("@VERSION4@", &fields.join("."));
    fs::create_dir_all(out_dir.join("assets")).unwrap();
    fs::copy("assets/app.ico", out_dir.join("assets/app.ico")).unwrap();
    fs::write(out_dir.join("dock.rc"), rc_text).unwrap();
    fs::write(out_dir.join("app.manifest"), manifest).unwrap();
    let out = out_dir.join("dock.res");
    let ok = Command::new(rc)
        .current_dir(&out_dir)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("dock.rc")
        .status()
        .expect("Windows SDK rc.exe");
    assert!(ok.success(), "Dock resources failed to compile");
    println!("cargo:rustc-link-arg-bin=HarborDock={}", out.display());
    println!("cargo:rustc-link-arg-bin=HarborDock=/MANIFEST:NO");
}
