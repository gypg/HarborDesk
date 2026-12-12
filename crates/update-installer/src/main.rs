fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("harbor-update-installer --apply REQUEST | --recover JOURNAL".into());
    }
    if args[0] == "--recover" {
        return harbor_update_installer::recover(std::path::Path::new(&args[1]));
    }
    #[cfg(windows)]
    if args[0] == "--apply" {
        use harbor_update_installer::*;
        let path = std::path::Path::new(&args[1]);
        let request: HelperRequest = read_json(path)?;
        let receipt = path
            .parent()
            .ok_or("missing request parent")?
            .join("helper-result.json");
        let result = (|| {
            if path.canonicalize().map_err(|e| e.to_string())?
                != request
                    .plan
                    .prepared
                    .directory
                    .join("install-request.json")
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                || request.parent.image != request.plan.target
            {
                return Err("helper request path/parent identity mismatch".into());
            }
            let parent = VerifiedParent::open(&request.parent)?;
            atomic_json(
                &path.parent().unwrap().join("helper-waiting.json"),
                &serde_json::json!({"pid":request.parent.pid,"created":request.parent.created,"image":request.parent.image,"identity_verified":true,"waiting":true}),
            )?;
            parent.wait(std::time::Duration::from_secs(60))?;
            execute(&request.plan, |_| Ok(()))
        })();
        atomic_json(
            &receipt,
            &serde_json::json!({"status":match &result{Ok(r)=>r.status.as_str(),Err(_)=>"failed"},"result":result.as_ref().ok(),"error":result.as_ref().err(),"parent_wait_seconds":60}),
        )?;
        match result {
            Ok(r) if r.status == "installed" => return Ok(()),
            Ok(r) => return Err(format!("{}: {:?}", r.status, r.error)),
            Err(e) => return Err(e),
        }
    }
    Err("unknown installer command/platform".into())
}
