fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let clipboard = args.iter().any(|a| a == "--clipboard-isolated");
    let native_edit = args.iter().any(|a| a == "--native-edit");
    match if native_edit {
        harbor_capture_panel::native_edit_self_check()
    } else if clipboard {
        harbor_capture_panel::clipboard_self_check()
    } else {
        harbor_capture_panel::self_check()
    } {
        Ok(()) => {
            let isolated = native_edit || clipboard;
            println!("{{\"capture_panel\":\"pass\",\"input\":\"generated\",\"hidden\":{},\"private_station\":{isolated},\"clipboard_isolated\":{clipboard},\"native_edit\":{isolated}}}", !isolated)
        }
        Err(error) => {
            eprintln!("截图面板自检失败：{error}");
            std::process::exit(1);
        }
    }
}
