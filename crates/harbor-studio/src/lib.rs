pub mod apps;
pub mod audio;
pub mod bridge;
pub mod desktop_tools;
pub mod widget_store;
#[cfg(windows)]
mod host;

#[cfg(windows)]
pub fn webview2_runtime_version() -> Option<String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString;
    use windows_core::{PCWSTR, PWSTR};

    unsafe {
        let mut version_ptr = PWSTR::null();
        if GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version_ptr).is_ok()
            && !version_ptr.is_null()
        {
            let text = version_ptr.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(version_ptr.0 as _));
            return text.filter(|s| !s.is_empty());
        }
    }
    None
}

#[cfg(not(windows))]
pub fn webview2_runtime_version() -> Option<String> {
    None
}

pub fn run_studio(initial_page: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let page = bridge::normalize_page(initial_page.unwrap_or("overview")).to_string();
        host::run_host(host::HostKind::Studio { initial_page: page })
    }
    #[cfg(not(windows))]
    {
        let _ = initial_page;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_quick_center(anchor: Option<[i32; 4]>) -> Result<(), String> {
    #[cfg(windows)]
    {
        host::run_host(host::HostKind::QuickCenter { anchor })
    }
    #[cfg(not(windows))]
    {
        let _ = anchor;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_launcher() -> Result<(), String> {
    #[cfg(windows)]
    {
        host::run_host(host::HostKind::Launcher)
    }
    #[cfg(not(windows))]
    {
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn run_glass_widget(kind: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let clean = widget_store::normalize_widget_kind(kind).to_string();
        host::run_host(host::HostKind::Widget { kind: clean })
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        Err("harbor-studio 仅支持 Windows".into())
    }
}

pub fn is_glass_widget_running(kind: &str) -> bool {
    #[cfg(windows)]
    {
        host::is_glass_widget_running(kind)
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        false
    }
}

pub fn close_glass_widget(kind: &str) -> bool {
    #[cfg(windows)]
    {
        host::close_glass_widget(kind)
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        false
    }
}

pub fn close_all_glass_widgets() {
    #[cfg(windows)]
    host::close_all_glass_widgets();
}

pub fn close_all_glass_widgets_preserve_session() {
    #[cfg(windows)]
    host::close_all_glass_widgets_preserve_session();
}

pub fn restore_saved_glass_widgets() {
    #[cfg(windows)]
    {
        let data = widget_store::load();
        if !data.auto_restore_widgets || data.open_widgets.is_empty() {
            return;
        }
        let kinds = data.open_widgets;
        let _ = std::thread::Builder::new()
            .name("harbor-widgets-restore".to_string())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(750));
                for kind in kinds {
                    if !is_glass_widget_running(&kind) {
                        let k = kind.clone();
                        let _ = std::thread::Builder::new()
                            .name(format!("harbor-widget-{k}"))
                            .spawn(move || {
                                let _ = run_glass_widget(&k);
                            });
                        std::thread::sleep(std::time::Duration::from_millis(140));
                    }
                }
            });
    }
}

pub fn broadcast_glass_widgets_refresh() {
    #[cfg(windows)]
    host::broadcast_glass_widgets_refresh();
}

pub fn self_check() -> Result<String, String> {
    let mut bridge = bridge::StudioBridge::new("overview");
    let state = bridge.full_state_json();
    let widgets = state["widgets"].as_array().map(|a| a.len()).unwrap_or(0);
    if widgets < 10 {
        return Err(format!("组件目录不完整：{widgets}"));
    }
    let (_, rejected) = bridge.handle_message(r#"{"id":"chk","action":"launchPanel","payload":{"flag":"cmd.exe"}}"#);
    if rejected["ok"].as_bool() != Some(false) {
        return Err("白名单校验未生效".into());
    }
    let version = webview2_runtime_version().unwrap_or_else(|| "missing".into());
    Ok(format!(
        "harbor-studio self-check OK (widgets={widgets}, webview2={version})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_webview2_runtime_safely() {
        let v = webview2_runtime_version();
        #[cfg(windows)]
        assert!(v.is_some(), "expected WebView2 runtime on this Windows machine");
    }

    #[test]
    fn studio_self_check_passes() {
        let summary = self_check().expect("self check should pass");
        assert!(summary.contains("harbor-studio self-check OK"));
    }
}
