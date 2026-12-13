use harbor_desktop_icon_visibility as icons;
use std::path::PathBuf;

fn main() {
    let result = execute();
    if let Err(error) = result {
        eprintln!("{error}");
        let a:Vec<_>=std::env::args().collect();if a.get(1).is_some_and(|v|v=="--qa-native"){if let Some(root)=a.get(2){let _=std::fs::write(std::path::Path::new(root).join("failure.txt"),&error);}}
        std::process::exit(1);
    }
}
fn execute() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.as_slice() == ["--self-check"] {
        icons::self_check()?;
        println!("PASS synthetic Shell transaction and clean restoration");
        return Ok(());
    }
    #[cfg(windows)]
    if args.as_slice() == ["--probe"] {
        use icons::model::ShellPort;
        let snapshot = icons::shell::NativeShell::connect().and_then(|p| p.snapshot());
        let value = match snapshot {
            Ok(s) => {
                serde_json::json!({"available":true,"interface":"IFolderView2","no_icons_mask":4096,"read_only":true,"shell_writes":0,"snapshot":s,"real_mutation_recovery":"pending_dedicated_test_account"})
            }
            Err(error) => {
                serde_json::json!({"available":false,"read_only":true,"shell_writes":0,"reason":error,"real_mutation_recovery":"pending_dedicated_test_account"})
            }
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    #[cfg(windows)]
    if args.len()==2 && args[0]=="--qa-native" {return icons::qa_native::run(&PathBuf::from(&args[1]));}
    #[cfg(windows)]
    if args.first().is_some_and(|a|a=="--guardian") {let rest:Vec<String>=args[1..].iter().map(|a|a.to_string_lossy().into_owned()).collect();return icons::guardian::watch(&rest,icons::recover_guardian);}
    #[cfg(windows)]
    if args.first().is_some_and(|a|a=="--qa-parent"||a=="--qa-sentinel") {
        let rest:Vec<String>=args[1..].iter().map(|a|a.to_string_lossy().into_owned()).collect();
        return if args[0]=="--qa-parent"{icons::qa_native::parent(&rest)}else{icons::qa_native::sentinel(&rest)};
    }
    let mut profile = None;
    let mut fixture: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let Some(value) = args.get(i + 1) else {
            return Err("用法: desktop-icons-manager --profile ABSOLUTE_DIR [--fixture-shell ABSOLUTE_JSON] | --probe | --self-check".into());
        };
        match args[i].to_str() {
            Some("--profile") if profile.is_none() => profile = Some(PathBuf::from(value)),
            #[cfg(feature = "qa-fixture")]
            Some("--fixture-shell") if fixture.is_none() => fixture = Some(PathBuf::from(value)),
            _ => return Err("未知或重复参数".into()),
        }
        i += 2;
    }
    let profile = profile.ok_or("请显式提供独立的 --profile 绝对目录")?;
    #[cfg(windows)]
    {
        if let Some(fixture) = fixture.take() {
            #[cfg(feature = "qa-fixture")]
            return icons::run_fixture(&profile, &fixture);
            #[cfg(not(feature = "qa-fixture"))]
            {
                let _ = fixture;
                return Err("未启用 QA 夹具".into());
            }
        }
        icons::run(&profile)
    }
    #[cfg(not(windows))]
    {
        let _ = (profile, fixture);
        Err("管理窗口需要 Windows".into())
    }
}
