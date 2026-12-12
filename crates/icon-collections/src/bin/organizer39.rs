use std::{ffi::OsString, path::Path};

fn run(args: &[OsString]) -> Result<(), String> {
    match args {
        [] => harbor_icon_collections::run_panel(None),
        [root] if root != "--help" && root != "--model-check" => {
            harbor_icon_collections::run_panel(Some(Path::new(root)))
        }
        [flag] if flag == "--model-check" => {
            println!(
                "纯模型契约通过：{} 项",
                harbor_icon_collections::model_check()?
            );
            Ok(())
        }
        [flag, directory] if flag == "--check" => {
            println!(
                "{:?}",
                harbor_icon_collections::run_qa(Path::new(directory))?
            );
            Ok(())
        }
        _ => Err("organizer39.exe [测试目录 | --model-check | --check 新QA目录]".into()),
    }
}
fn main() {
    if let Err(error) = run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
