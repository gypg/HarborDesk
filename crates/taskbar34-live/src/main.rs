#![cfg_attr(windows, windows_subsystem="windows")]
use std::path::PathBuf;
fn main(){if let Err(e)=execute(){eprintln!("{e}");let a:Vec<_>=std::env::args().collect();if a.get(1).is_some_and(|v|v=="--qa-native"){if let Some(root)=a.get(2){let _=std::fs::write(std::path::Path::new(root).join("failure.txt"),&e);}}std::process::exit(1);}}
fn execute()->Result<(),String>{
 let args:Vec<String>=std::env::args().skip(1).collect();
 #[cfg(windows)]{
  if args.first().is_some_and(|a|a=="--guardian"){return harbor_taskbar34_live::guardian::watch(&args[1..],|root|harbor_taskbar34_live::policy_window::recover_guardian(root,args.get(5).map(std::path::Path::new)));}
  if args.first().is_some_and(|a|a=="--qa-parent"){return harbor_taskbar34_live::qa::parent(&args[1..]);}
  if args.first().is_some_and(|a|a=="--qa-sentinel"){return harbor_taskbar34_live::qa::sentinel(&args[1..]);}
  if args.first().is_some_and(|a|a=="--qa-core"){return harbor_taskbar34_live::qa::core_child(&args[1..]);}
  if args.first().is_some_and(|a|a=="--qa-native"){return harbor_taskbar34_live::qa::run(&PathBuf::from(args.get(1).ok_or("qa_root")?));}
  if args.as_slice()==["--legacy"]{return harbor_taskbar34_live::run_legacy_product();}
  if args.is_empty(){return harbor_taskbar34_live::run_product();}
  let mut root=None;let mut payload=None;for pair in args.chunks(2){if pair.len()!=2{return Err("用法: desktop49-taskbar --profile ABS --payload ABS | --legacy".into());}match pair[0].as_str(){"--profile" if root.is_none()=>root=Some(PathBuf::from(&pair[1])),"--payload" if payload.is_none()=>payload=Some(PathBuf::from(&pair[1])),_=>return Err("未知或重复参数".into())}}
  harbor_taskbar34_live::policy_window::run(&root.ok_or("--profile 必须提供绝对目录")?,&payload.ok_or("--payload 必须提供原版载荷目录")?,None)
 }
 #[cfg(not(windows))]{let _=args;Err("Windows required".into())}
}
