fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let result = if args.len()==3 && args[1]=="--observe" {
        harbor_control_center::observe_devices(std::path::Path::new(&args[2]))
    } else if args.len()==3 && args[1]=="--production" {
        harbor_control_center::production_self_check().and_then(|report|
            std::fs::write(&args[2],report).map_err(|e|e.to_string()))
    } else if args.len()==3 && args[1]=="--bridge" {
        harbor_tray_bridge::native_self_check().and_then(|report|
            std::fs::write(&args[2],report).map_err(|e|e.to_string()))
    } else if args.len()==3 && args[1]=="--replay" {
        harbor_control_center::native_input_self_check().and_then(|report|
            std::fs::write(&args[2],report).map_err(|e|e.to_string()))
    } else if args.len()==3 && args[1]=="--native" {
        harbor_control_center::device_self_check().and_then(|()|
            harbor_control_center::native_device_self_check()).and_then(|report|
                std::fs::write(&args[2],report).map_err(|e|e.to_string()))
    } else if args.len()==2 && args[1]=="--self-check" {
        harbor_control_center::device_self_check()
    } else { Err("使用 --observe <报告路径> 或 --self-check".into()) };
    if let Err(e) = result { eprintln!("{e}"); std::process::exit(1); }
}
