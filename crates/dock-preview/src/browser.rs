//! Capture the selected browser identity before creating a child sessions panel.
use harbor_browser_pin::{bridge::Server, sessions::{Binding, State}, Pin};
use std::{path::{Path,PathBuf},process::Command};
fn local(name:&str)->Result<PathBuf,String>{std::env::var_os(name).map(PathBuf::from).filter(|p|p.is_absolute()).ok_or_else(||format!("找不到{name}配置目录"))}
pub fn service_root()->Result<PathBuf,String>{Ok(harbor_app_preferences::resolve_data_root_from_env().ok_or("找不到本地配置目录")?.join("InteractiveDock"))}
pub fn start_service()->Result<Option<Server>,String>{
    let root=service_root()?;
    match Server::start(&root){Ok(server)=>Ok(Some(server)),Err(error) if error.contains("已有")=>Ok(None),Err(error)=>Err(error)}
}
pub fn binding(pin:&Pin)->Result<Binding,String>{Binding::from_pin(pin,&local("LOCALAPPDATA")?,&local("APPDATA")?)}
pub fn for_program(program:&harbor_dock_pins::Program)->Result<Binding,String>{
    let (_,pin)=harbor_browser_pin::resolve_drop(program.source())?;binding(&pin)
}
pub fn edge_binding()->Result<Binding,String>{binding(&crate::edge::bound_pin()?)}
pub fn launch(binding:Binding)->Result<(),String>{
    binding.validate()?;let encoded=serde_json::to_string(&binding).map_err(|e|e.to_string())?;
    harbor_app_preferences::trial::inherit(&mut Command::new(std::env::current_exe().map_err(|e|e.to_string())?)).args(["--browser-closed-binding",&encoded]).spawn()
        .map(|_|()).map_err(|e|format!("最近关闭窗口未能打开：{e}"))
}
pub fn run(encoded:&str)->Result<(),String>{
    let binding:Binding=serde_json::from_str(encoded).map_err(|e|e.to_string())?;
    harbor_edge_document_panel::closed::run(binding,service_root()?)
}
pub fn inspect(encoded:&str)->Result<State,String>{
    let binding:Binding=serde_json::from_str(encoded).map_err(|e|e.to_string())?;Ok(harbor_browser_pin::sessions::read_native(&binding))
}
pub fn check(root:&Path)->Result<(),String>{harbor_edge_document_panel::closed::self_check(root)}
