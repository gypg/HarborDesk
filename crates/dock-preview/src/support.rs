use serde::Serialize;

pub const MIN_WINDOWS_BUILD: u32 = 19041;
pub const SUPPORTED_ARCH: &str = "x86_64";
pub const STARTUP_REGISTRY_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const STARTUP_REGISTRY_VALUE: &str = "HarborDesk";
pub const CALLBACK_PROTOCOL_SCHEME: &str = "harbordock";
pub const CALLBACK_PROTOCOL_KEY: &str = r"HKCU\Software\Classes\harbordock";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SupportVerdict {
    pub supported: bool,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeDependencies {
    pub requires_webview2: bool,
    pub full_ui_requires_webview2: bool,
    pub webview2_runtime_version: Option<String>,
    pub requires_dotnet: bool,
    pub requires_vc_redist: bool,
    pub requires_admin: bool,
    pub external_runtimes: Vec<&'static str>,
    pub builtin_windows_apis: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DisplayReport {
    primary: bool,
    width: i32,
    height: i32,
    scale_percent: Option<u32>,
}

fn connected_displays() -> Vec<DisplayReport> {
    #[cfg(windows)]
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    harbor_app_preferences::display::connected()
        .iter()
        .map(|display| {
            #[cfg(windows)]
            let scale_percent = unsafe {
                let (mut horizontal, mut vertical) = (0, 0);
                let result = GetDpiForMonitor(
                    display.handle,
                    MDT_EFFECTIVE_DPI,
                    &mut horizontal,
                    &mut vertical,
                );
                (result == 0 && horizontal > 0).then(|| (horizontal * 100 + 48) / 96)
            };
            #[cfg(not(windows))]
            let scale_percent = None;
            DisplayReport {
                primary: display.primary,
                width: display.width,
                height: display.height,
                scale_percent,
            }
        })
        .collect()
}

fn windows_generation(build: u32) -> &'static str {
    match build {
        22000.. => "Windows 11",
        10240.. => "Windows 10",
        _ => "unknown",
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InstallContract {
    pub install_root: &'static str,
    pub user_data_preserved: Vec<&'static str>,
    pub startup_registry_key: &'static str,
    pub startup_registry_value: &'static str,
    pub callback_protocol_scheme: &'static str,
    pub callback_protocol_key: &'static str,
    pub callback_command_template: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct SupportScopeReport {
    pub schema: u32,
    pub product: &'static str,
    pub version: &'static str,
    pub target_architecture: &'static str,
    pub target_binary_format: &'static str,
    pub min_windows_build: u32,
    pub detected_architecture: String,
    pub detected_os_build: u32,
    pub detected_os_ubr: Option<u32>,
    pub detected_product_name: String,
    pub detected_display_version: String,
    pub detected_windows_generation: &'static str,
    pub displays: Vec<DisplayReport>,
    pub supported: bool,
    pub unsupported_reasons: Vec<String>,
    pub unsupported_targets: Vec<&'static str>,
    pub runtime_dependencies: RuntimeDependencies,
    pub install_contract: InstallContract,
}

pub fn normalize_arch(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => "x86_64",
        "arm64" | "aarch64" => "arm64",
        "x86" | "i386" | "i686" | "intel" => "x86",
        _ => "unknown",
    }
}

pub fn evaluate_support_scope(arch: &str, os_build: u32) -> SupportVerdict {
    let normalized = normalize_arch(arch);
    let mut reasons = Vec::new();
    match normalized {
        "x86_64" => {}
        "arm64" => reasons.push(
            "Windows ARM64 is not supported in this release (Windows x64 PE32+ only)".into(),
        ),
        "x86" => reasons.push(
            "32-bit Windows x86 is not supported in this release (Windows x64 PE32+ only)".into(),
        ),
        _ => reasons.push(format!(
            "CPU architecture '{arch}' is not supported (Windows x64 PE32+ only)"
        )),
    }
    if os_build < MIN_WINDOWS_BUILD {
        reasons.push(format!(
            "Windows build {os_build} is below the minimum supported Windows 10 2004 build {MIN_WINDOWS_BUILD}"
        ));
    }
    SupportVerdict {
        supported: reasons.is_empty(),
        reasons,
    }
}

#[cfg(windows)]
fn detect_native_arch() -> String {
    use windows_sys::Win32::System::SystemInformation::{
        GetNativeSystemInfo, PROCESSOR_ARCHITECTURE_AMD64, PROCESSOR_ARCHITECTURE_ARM64,
        PROCESSOR_ARCHITECTURE_INTEL, SYSTEM_INFO,
    };
    let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetNativeSystemInfo(&mut info) };
    let arch = unsafe { info.Anonymous.Anonymous.wProcessorArchitecture };
    match arch {
        PROCESSOR_ARCHITECTURE_AMD64 => "x86_64".into(),
        PROCESSOR_ARCHITECTURE_ARM64 => "arm64".into(),
        PROCESSOR_ARCHITECTURE_INTEL => "x86".into(),
        other => format!("unknown({other})"),
    }
}

#[cfg(not(windows))]
fn detect_native_arch() -> String {
    std::env::consts::ARCH.into()
}

#[cfg(windows)]
fn read_current_version_reg() -> (u32, Option<u32>, String, String) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        KEY_WOW64_64KEY, REG_DWORD, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain([0]).collect()
    }

    fn query_sz(hkey: HKEY, name: &str) -> Option<String> {
        let wname = wide(name);
        let mut kind = 0u32;
        let mut bytes = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null(),
                &mut kind,
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if rc != ERROR_SUCCESS || kind != REG_SZ || bytes < 2 || bytes > 4096 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize + 1) / 2];
        let mut out_bytes = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null(),
                &mut kind,
                buf.as_mut_ptr().cast(),
                &mut out_bytes,
            )
        };
        if rc != ERROR_SUCCESS || kind != REG_SZ {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    fn query_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let wname = wide(name);
        let mut kind = 0u32;
        let mut value = 0u32;
        let mut bytes = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null(),
                &mut kind,
                (&mut value as *mut u32).cast(),
                &mut bytes,
            )
        };
        if rc == ERROR_SUCCESS && kind == REG_DWORD && bytes == 4 {
            Some(value)
        } else {
            None
        }
    }

    let subkey = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut hkey: HKEY = 0;
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            KEY_READ | KEY_WOW64_64KEY,
            &mut hkey,
        )
    };
    if rc != ERROR_SUCCESS {
        return (0, None, String::new(), String::new());
    }
    let build = query_sz(hkey, "CurrentBuildNumber")
        .or_else(|| query_sz(hkey, "CurrentBuild"))
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let ubr = query_dword(hkey, "UBR");
    let product = query_sz(hkey, "ProductName").unwrap_or_default();
    let display = query_sz(hkey, "DisplayVersion")
        .or_else(|| query_sz(hkey, "ReleaseId"))
        .unwrap_or_default();
    unsafe { RegCloseKey(hkey) };
    (build, ubr, product, display)
}

#[cfg(not(windows))]
fn read_current_version_reg() -> (u32, Option<u32>, String, String) {
    (0, None, String::new(), String::new())
}

pub fn collect_report(version: &'static str) -> SupportScopeReport {
    let detected_arch = detect_native_arch();
    let (os_build, ubr, product_name, display_version) = read_current_version_reg();
    let verdict = evaluate_support_scope(&detected_arch, os_build);
    SupportScopeReport {
        schema: 1,
        product: "HarborDock",
        version,
        target_architecture: SUPPORTED_ARCH,
        target_binary_format: "Windows x64 PE32+ (static CRT)",
        min_windows_build: MIN_WINDOWS_BUILD,
        detected_architecture: detected_arch,
        detected_os_build: os_build,
        detected_os_ubr: ubr,
        detected_product_name: product_name,
        detected_display_version: display_version,
        detected_windows_generation: windows_generation(os_build),
        displays: connected_displays(),
        supported: verdict.supported,
        unsupported_reasons: verdict.reasons,
        unsupported_targets: vec!["arm64", "x86", "windows-lt-19041", "macos", "linux"],
        runtime_dependencies: RuntimeDependencies {
            requires_webview2: false,
            full_ui_requires_webview2: true,
            webview2_runtime_version: harbor_studio::webview2_runtime_version(),
            requires_dotnet: false,
            requires_vc_redist: false,
            requires_admin: false,
            external_runtimes: vec![],
            builtin_windows_apis: vec![
                "Win32",
                "Direct3D 11",
                "Direct2D",
                "DirectWrite",
                "DXGI",
                "DWM",
                "WASAPI",
                "WinHTTP",
                "DPAPI",
                "Shell32",
                "ComCtl32",
            ],
        },
        install_contract: InstallContract {
            install_root: r"%LOCALAPPDATA%\Programs\HarborDock",
            user_data_preserved: vec![r"%LOCALAPPDATA%\HarborDesk", r"%APPDATA%\HarborDesk"],
            startup_registry_key: STARTUP_REGISTRY_KEY,
            startup_registry_value: STARTUP_REGISTRY_VALUE,
            callback_protocol_scheme: CALLBACK_PROTOCOL_SCHEME,
            callback_protocol_key: CALLBACK_PROTOCOL_KEY,
            callback_command_template: "\"<active-HarborDock.exe>\" --login-callback \"%1\"",
        },
    }
}

pub fn print_support_scope(version: &'static str) -> Result<(), String> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let report = collect_report(version);
    let json = serde_json::to_string(&report).map_err(|e| e.to_string())?;
    crate::write_stdout_line(&json)?;
    if report.supported {
        Ok(())
    } else {
        Err(report.unsupported_reasons.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_win10_19041_19045_and_win11_x64() {
        for build in [19041, 19045, 22621, 22631, 26100] {
            let v = evaluate_support_scope("x86_64", build);
            assert!(v.supported, "build {build} should be supported: {:?}", v.reasons);
            assert!(v.reasons.is_empty());
        }
        assert!(evaluate_support_scope("AMD64", 19045).supported);
    }

    #[test]
    fn rejects_arm64_x86_and_old_windows_builds() {
        let arm = evaluate_support_scope("arm64", 26100);
        assert!(!arm.supported);
        assert!(arm.reasons.iter().any(|r| r.contains("ARM64")));

        let aarch64 = evaluate_support_scope("aarch64", 22621);
        assert!(!aarch64.supported);
        assert!(aarch64.reasons.iter().any(|r| r.contains("ARM64")));

        let x86 = evaluate_support_scope("x86", 19045);
        assert!(!x86.supported);
        assert!(x86.reasons.iter().any(|r| r.contains("x86")));

        let old = evaluate_support_scope("x86_64", 18363);
        assert!(!old.supported);
        assert!(old.reasons.iter().any(|r| r.contains("19041")));

        let both = evaluate_support_scope("arm64", 17763);
        assert!(!both.supported);
        assert_eq!(both.reasons.len(), 2);
    }

    #[test]
    fn distinguish_native_fallback_from_full_ui_requirements() {
        let report = collect_report("0.6.0-preview.27");
        assert!(!report.runtime_dependencies.requires_webview2);
        assert!(report.runtime_dependencies.full_ui_requires_webview2);
        assert_eq!(report.runtime_dependencies.webview2_runtime_version, harbor_studio::webview2_runtime_version());
        assert!(!report.runtime_dependencies.requires_dotnet);
        assert!(!report.runtime_dependencies.requires_vc_redist);
        assert!(!report.runtime_dependencies.requires_admin);
        assert!(report.runtime_dependencies.external_runtimes.is_empty());
        assert_eq!(report.install_contract.startup_registry_value, "HarborDesk");
        assert_eq!(report.install_contract.callback_protocol_scheme, "harbordock");
        assert!(report.unsupported_targets.contains(&"arm64"));
    }

    #[test]
    fn generations_use_the_build_even_with_legacy_product_names() {
        assert_eq!(windows_generation(0), "unknown");
        assert_eq!(windows_generation(19045), "Windows 10");
        for build in [22000, 22631, 26100] {
            assert_eq!(windows_generation(build), "Windows 11");
        }
    }
}
