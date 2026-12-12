#[cfg(windows)]
use std::{ffi::OsString, path::Path};
#[cfg(windows)]
fn run(args: &[OsString]) -> Result<(), String> {
    match args{
        []=>harbor_icon_collections::run_panel(None),
        [flag,directory] if flag=="--check"=>{println!("{}",harbor_icon_collections::run_parity_qa(Path::new(directory))?);Ok(())},
        [flag,directory] if flag=="--restart-write"=>{println!("{}",harbor_icon_collections::restart_write(Path::new(directory))?);Ok(())},
        [flag,directory] if flag=="--restart-read"=>{println!("{}",harbor_icon_collections::restart_read(Path::new(directory))?);Ok(())},
        [flag,state,user,public] if flag=="--controlled"=>harbor_icon_collections::run_controlled(Path::new(state),harbor_icon_collections::desktop::DesktopRoots::controlled(user.into(),public.into())?),
        [flag] if flag=="--model-check"=>{println!("{}",harbor_icon_collections::model_check()?);Ok(())},
        [root] if root!="--help"=>harbor_icon_collections::run_panel(Some(Path::new(root))),
        _=>Err("organizer45.exe [目录 | --check 新QA目录 | --controlled 状态目录 User来源 Public来源 | --restart-write 新目录 | --restart-read 目录]".into())
    }
}
#[cfg(windows)]
fn main() {
    if let Err(e) = run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("organizer45 需要 Windows 原生宿主");
    std::process::exit(1);
}
