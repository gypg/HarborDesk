use harbor_taskbar34_live::Error;

#[cfg(feature = "test-shell")]
fn injected(args: Vec<std::ffi::OsString>) -> Result<serde_json::Value, Error> {
    use harbor_taskbar34_live::{
        guarded::Guarded,
        injected::FileAppBar,
        journal::{new_report, FileJournal, RootLock},
        Controller, Journal, Shell,
    };
    use std::path::PathBuf;
    let mut root = None;
    let mut action = None;
    let mut flags = None;
    let mut cut = None;
    let mut report = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(Error::new("arguments"))?;
        match arg.to_str() {
            Some("--injected") if root.is_none() => root = Some(PathBuf::from(value)),
            Some("--action") if action.is_none() => {
                action = Some(value.into_string().map_err(|_| Error::new("arguments"))?)
            }
            Some("--flags") if flags.is_none() => {
                flags = Some(
                    value
                        .to_str()
                        .and_then(|s| s.parse::<u32>().ok())
                        .ok_or(Error::new("arguments"))?,
                )
            }
            Some("--cut") if cut.is_none() => {
                cut = Some(value.into_string().map_err(|_| Error::new("arguments"))?)
            }
            Some("--report") if report.is_none() => report = Some(PathBuf::from(value)),
            _ => return Err(Error::new("arguments")),
        }
    }
    let root = root.ok_or(Error::new("arguments"))?;
    if flags.is_some() && !matches!(action.as_deref(), Some("init" | "user-flags" | "restart")) {
        return Err(Error::new("arguments"));
    }
    if report.as_ref().is_some_and(|p| p.exists()) {
        return Err(Error::new("report_exists"));
    }
    if cut.as_deref().is_some_and(|s| {
        ![
            "after_wal",
            "after_set",
            "after_applied",
            "before_restore_set",
            "after_restore_set",
        ]
        .contains(&s)
    }) || cut.is_some() && !matches!(action.as_deref(), Some("preview" | "restore"))
    {
        return Err(Error::new("arguments"));
    }
    let lock = RootLock::acquire(&root)?;
    let api = FileAppBar::new(&root);
    if action.as_deref() == Some("init") {
        api.init(flags.unwrap_or(2))?;
    }
    if matches!(action.as_deref(), Some("user-flags" | "restart")) {
        api.edit(
            flags.ok_or(Error::new("arguments"))?,
            action.as_deref() == Some("restart"),
        )?;
    }
    if matches!(
        action.as_deref(),
        Some("reject" | "ignore" | "unavailable" | "clear-fault")
    ) {
        let mut s = api.state()?;
        s.reject = action.as_deref() == Some("reject");
        s.ignore = action.as_deref() == Some("ignore");
        s.available = action.as_deref() != Some("unavailable");
        api.save(&s)?;
    }
    let c = Controller::open(Guarded::new(api), FileJournal::new(&root));
    let Some(action) = action else {
        return harbor_taskbar34_live::native::run(c, lock, report, true);
    };
    let mut c = c?;
    let checkpoint = |point: &str| {
        if cut.as_deref() == Some(point) {
            std::process::exit(86);
        }
    };
    let outcome = match action.as_str() {
        "preview" => Some(c.preview_checkpoint(format!("cli-{}", std::process::id()), checkpoint)?),
        "restore" => Some(c.restore_checkpoint(true, checkpoint)?),
        "close" => Some(c.close()?),
        "abandon" => Some(c.abandon()?),
        "status" | "init" | "user-flags" | "restart" | "reject" | "ignore" | "unavailable"
        | "clear-fault" => None,
        _ => return Err(Error::new("arguments")),
    };
    let result = serde_json::json!({"schema":1,"backend":"owned_injected_shell","ok":true,
        "outcome":outcome,"state":c.shell.api.state()?,"phase":c.record().map(|r|r.phase),
        "wal_pending":c.journal.load()?.is_some(),"setter_calls":c.shell.setter_calls(),"real_setter_calls":0});
    if let Some(path) = report {
        new_report(&path, &result)?;
    }
    Ok(result)
}

fn run() -> Result<serde_json::Value, Error> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        return Ok(serde_json::json!({"name":"Taskbar34Live","version":"0.1.0",
            "test_shell_feature":cfg!(feature="test-shell")}));
    }
    if !args.is_empty() {
        #[cfg(feature = "test-shell")]
        return injected(args);
        #[cfg(not(feature = "test-shell"))]
        return Err(Error::new("arguments"));
    }
    // An explicit product entry opens a read-only panel. Only its Preview button
    // authorizes the setter. Never run this branch during injected tests.
    harbor_taskbar34_live::run_product().map_err(|_| Error::new("product_panel_failed"))?;
    Ok(serde_json::json!({"schema":1,"backend":"system_appbar","closed":true}))
}
fn main() {
    match run() {
        Ok(v) => println!("{v}"),
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({"schema":1,"ok":false,"error_code":e.code})
            );
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
