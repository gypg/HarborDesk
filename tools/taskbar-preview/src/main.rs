use std::path::PathBuf;
use taskbar_preview::{Controller, Error, Journal};
use taskbar_preview::{isolated::{FileBackend, OwnershipLock}, journal::{new_report, FileJournal}};

#[derive(Default)]
struct Args {
    isolated: Option<PathBuf>, action: Option<String>, flags: Option<u32>,
    report: Option<PathBuf>, crash: Option<String>, touches: bool,
}

fn parse() -> Result<Args, Error> {
    let mut out = Args::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let flag = arg.to_str().ok_or(Error::new("arguments"))?;
        match flag {
            "--isolated" if out.isolated.is_none() => out.isolated = Some(args.next().ok_or(Error::new("arguments"))?.into()),
            "--report" if out.report.is_none() => out.report = Some(args.next().ok_or(Error::new("arguments"))?.into()),
            "--action" if out.action.is_none() => out.action = Some(args.next().and_then(|s| s.into_string().ok()).ok_or(Error::new("arguments"))?),
            "--flags" if out.flags.is_none() => out.flags = Some(args.next().and_then(|s| s.to_str()?.parse().ok()).ok_or(Error::new("arguments"))?),
            "--crash" if out.crash.is_none() => out.crash = Some(args.next().and_then(|s| s.into_string().ok()).ok_or(Error::new("arguments"))?),
            "--touch-autohide" if !out.touches => out.touches = true,
            _ => return Err(Error::new("arguments")),
        }
    }
    if out.report.as_ref().is_some_and(|p| p.exists()) { return Err(Error::new("report_exists")); }
    if out.isolated.is_none() && (out.flags.is_some() || out.crash.is_some() || out.touches
        || out.action.as_deref().is_some_and(|a| a != "read-system")) {
        return Err(Error::new("read_only"));
    }
    if out.crash.as_deref().is_some_and(|c| !["after_wal", "after_set", "after_restore_set"].contains(&c)) {
        return Err(Error::new("arguments"));
    }
    Ok(out)
}

fn run(args: Args) -> Result<serde_json::Value, Error> {
    if args.action.as_deref() == Some("read-system") {
        let state = taskbar_preview::system_read::read()?;
        let result = serde_json::json!({
            "schema": 1, "backend": "system_read_only", "state": state,
            "real_setter_calls": 0, "ok": true });
        if let Some(path) = &args.report { new_report(path, &result)?; }
        return Ok(result);
    }
    if let Some(root) = &args.isolated {
        let lock = OwnershipLock::acquire(root)?;
        let backend = FileBackend::new(root);
        let journal = FileJournal::new(root);
        let Some(action) = &args.action else {
            return taskbar_preview::native::run(Some((backend, journal, lock)), args.report);
        };
        let mut controller = Controller::new(backend, journal);
        let checkpoint = |point: &str| {
            if args.crash.as_deref() == Some(point) { std::process::exit(86); }
        };
        let outcome = match action.as_str() {
            "init" => { controller.backend.initialize(args.flags.unwrap_or(2))?; None },
            "preview" => Some(controller.preview_checkpoint(transaction(), checkpoint)?),
            "restore" | "recover" => Some(controller.restore_checkpoint(checkpoint)?),
            "status" => None,
            "user-flags" => { controller.backend.user_flags(args.flags.ok_or(Error::new("arguments"))?, args.touches)?; None },
            "restart" => { controller.backend.restart(args.flags.ok_or(Error::new("arguments"))?)?; None },
            "reject-set" => { controller.backend.fault(true, false, true)?; None },
            "ignore-set" => { controller.backend.fault(false, true, true)?; None },
            "unsupported" => { controller.backend.fault(false, false, false)?; None },
            "clear-fault" => { controller.backend.fault(false, false, true)?; None },
            _ => return Err(Error::new("arguments")),
        };
        let result = serde_json::json!({ "schema": 1, "backend": "isolated_file", "ok": true,
            "outcome": outcome, "state": controller.backend.state()?,
            "wal_pending": controller.journal.load()?.is_some(), "real_setter_calls": 0 });
        if let Some(path) = &args.report { new_report(path, &result)?; }
        return Ok(result);
    }
    taskbar_preview::native::run(None, args.report)
}

pub fn transaction() -> String {
    format!("preview-{}-{}", std::process::id(), std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos())
}

fn main() {
    match parse().and_then(run) {
        Ok(value) => println!("{}", value),
        Err(error) => {
            println!("{}", serde_json::json!({"schema":1, "ok":false,
                "error_code":error.code, "real_setter_calls":0}));
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
