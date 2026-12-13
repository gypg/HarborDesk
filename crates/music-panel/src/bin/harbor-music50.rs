#![cfg_attr(windows, windows_subsystem = "windows")]
use std::path::PathBuf;
fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut profile = None;
    let mut config = None;
    let mut report = None;
    let mut hidden = false;
    let mut visual=None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--profile") => profile = args.next().map(PathBuf::from),
            Some("--config") => config = args.next().map(PathBuf::from),
            Some("--state-report") => report = args.next().map(PathBuf::from),
            Some("--hidden") => hidden = true,
            Some("--visual-config") => visual=args.next().map(PathBuf::from),
            Some("--self-check") => {
                if harbor_music_panel::self_check().is_err() {
                    std::process::exit(1);
                }
                return;
            }
            _ => std::process::exit(2),
        }
    }
    let result=match (profile,config) {
        (Some(p),Some(c)) if p.is_absolute() && c.is_absolute()=>harbor_music_panel::run_music50_visual(&p,&c,visual.as_deref(),!hidden,report.as_deref()),
        _=>Err("required: --profile <absolute directory> --config <absolute JSON>; optional --hidden --state-report <JSON>".into()),
    };
    if let Err(error) = result {
        if let Some(path) = report {
            let _ = std::fs::write(path, serde_json::json!({"startup_error":error}).to_string());
        }
        std::process::exit(1);
    }
}
