use serde::Serialize;

pub const ACCOUNT_WINDOW_CLASS: &str = "HarborDock.Account44.Native";
pub const CALLBACK_MAGIC: usize = 0x41434344;
pub const MAX_CALLBACK_URI_BYTES: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedCallback {
    pub raw_uri: String,
    pub scheme: String,
    pub has_code: bool,
    pub has_state: bool,
    pub has_error: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CallbackHandoffReceipt {
    pub delivered: bool,
    pub scheme: String,
    pub has_code: bool,
    pub has_state: bool,
    pub has_error: bool,
    pub target_window_class: &'static str,
}

pub fn validate_callback_uri(raw: &str) -> Result<ValidatedCallback, String> {
    if raw.is_empty() || raw.len() > MAX_CALLBACK_URI_BYTES {
        return Err("callback URI is empty or exceeds 8192 bytes".into());
    }
    if raw
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b.is_ascii_whitespace() || b == b'#' || b == b'\\')
    {
        return Err("callback URI contains forbidden control, whitespace, fragment, or backslash characters".into());
    }
    let Some((scheme_raw, after_scheme)) = raw.split_once("://") else {
        return Err("callback URI is missing a supported protocol scheme".into());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "harbordock" && scheme != "lume" {
        return Err(format!(
            "callback URI scheme '{scheme}' is not allowed (expected harbordock:// or lume://)"
        ));
    }
    let (authority_and_path, query) = match after_scheme.split_once('?') {
        Some((head, q)) => (head, Some(q)),
        None => (after_scheme, None),
    };
    let authority_norm = authority_and_path.trim_end_matches('/').to_ascii_lowercase();
    if authority_norm != "login" {
        return Err("callback URI host/path must target 'login'".into());
    }

    let mut has_code = false;
    let mut has_state = false;
    let mut has_error = false;
    if let Some(q) = query {
        for pair in q.split('&').filter(|s| !s.is_empty()) {
            let key = pair.split('=').next().unwrap_or("");
            match key {
                "code" => has_code = true,
                "state" => has_state = true,
                "error" => has_error = true,
                _ => {}
            }
        }
    }
    if !has_code && !has_error {
        return Err("callback URI must contain either 'code' or 'error' query parameter".into());
    }

    Ok(ValidatedCallback {
        raw_uri: raw.to_string(),
        scheme,
        has_code,
        has_state,
        has_error,
    })
}

#[cfg(windows)]
mod win32_relay {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetClassNameW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
        WM_COPYDATA,
    };

    #[repr(C)]
    struct CopyDataStruct {
        dw_data: usize,
        cb_data: u32,
        lp_data: *const core::ffi::c_void,
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain([0]).collect()
    }

    struct EnumSearch {
        class_name: &'static str,
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam as *mut EnumSearch);
        let mut buf = [0u16; 128];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            if name == search.class_name {
                search.found = hwnd;
                return 0;
            }
        }
        TRUE
    }

    pub fn find_receiver_window(title: Option<&str>) -> HWND {
        let class_w = wide(ACCOUNT_WINDOW_CLASS);
        if let Some(title) = title {
            let title_w = wide(title);
            return unsafe { FindWindowW(class_w.as_ptr(), title_w.as_ptr()) };
        }
        let mut search = EnumSearch {
            class_name: ACCOUNT_WINDOW_CLASS,
            found: 0,
        };
        unsafe {
            EnumWindows(Some(enum_proc), (&mut search as *mut EnumSearch) as LPARAM);
        }
        search.found
    }

    pub fn relay_validated(
        validated: &ValidatedCallback,
        window_title: Option<&str>,
    ) -> Result<CallbackHandoffReceipt, String> {
        let hwnd = find_receiver_window(window_title);
        if hwnd == 0 {
            return Err(
                "no active HarborDock sign-in window is waiting for a login callback".into(),
            );
        }
        let bytes = validated.raw_uri.as_bytes();
        let cds = CopyDataStruct {
            dw_data: CALLBACK_MAGIC,
            cb_data: bytes.len() as u32,
            lp_data: bytes.as_ptr().cast(),
        };
        let mut answer = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                0,
                (&cds as *const CopyDataStruct) as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                3000,
                &mut answer,
            )
        };
        if ok == 0 || answer != 1 {
            return Err("active HarborDock sign-in window rejected or timed out on callback delivery".into());
        }
        Ok(CallbackHandoffReceipt {
            delivered: true,
            scheme: validated.scheme.clone(),
            has_code: validated.has_code,
            has_state: validated.has_state,
            has_error: validated.has_error,
            target_window_class: ACCOUNT_WINDOW_CLASS,
        })
    }
}

#[cfg(not(windows))]
mod win32_relay {
    use super::*;
    pub fn relay_validated(
        _validated: &ValidatedCallback,
        _window_title: Option<&str>,
    ) -> Result<CallbackHandoffReceipt, String> {
        Err("login callback relay is only supported on Windows".into())
    }
}

pub fn handle_login_callback(raw_uri: &str, window_title: Option<&str>) -> Result<(), String> {
    let validated = validate_callback_uri(raw_uri)?;
    let receipt = win32_relay::relay_validated(&validated, window_title)?;
    let json = serde_json::to_string(&receipt).map_err(|e| e.to_string())?;
    crate::write_stdout_line(&json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_harbordock_and_lume_callback_uris() {
        let ok = validate_callback_uri("harbordock://login?code=abc123&state=xyz789").unwrap();
        assert_eq!(ok.scheme, "harbordock");
        assert!(ok.has_code);
        assert!(ok.has_state);
        assert!(!ok.has_error);

        let lume = validate_callback_uri("LUME://LOGIN/?error=access_denied&state=s1").unwrap();
        assert_eq!(lume.scheme, "lume");
        assert!(!lume.has_code);
        assert!(lume.has_state);
        assert!(lume.has_error);
    }

    #[test]
    fn rejects_invalid_schemes_hosts_and_forbidden_chars_without_leaking_secrets() {
        let cases = [
            "",
            "javascript:alert(1)",
            "http://127.0.0.1:8080/callback?code=SECRET_TOKEN_1",
            "https://evil.example/login?code=SECRET_TOKEN_2",
            "harbordock://other?code=SECRET_TOKEN_3",
            "harbordock://login?code=SECRET_TOKEN_4#frag",
            "harbordock://login?code=SECRET_TOKEN_5\\slash",
            "harbordock://login?code=SECRET TOKEN_6",
            "harbordock://login?state=ONLY_STATE_7",
        ];
        for raw in cases {
            let err = validate_callback_uri(raw).unwrap_err();
            assert!(!err.contains("SECRET_TOKEN"), "error leaked secret for {raw}: {err}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn relays_validated_callback_via_wm_copydata_to_native_window() {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::sync::{Arc, Mutex};
        use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
            PostMessageW, RegisterClassW, SetWindowLongPtrW, GetWindowLongPtrW, TranslateMessage,
            GWLP_USERDATA, MSG, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WNDCLASSW,
        };

        #[repr(C)]
        struct RawCopyData {
            dw_data: usize,
            cb_data: u32,
            lp_data: *const u8,
        }

        fn wide(s: &str) -> Vec<u16> {
            OsStr::new(s).encode_wide().chain([0]).collect()
        }

        unsafe extern "system" fn wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if msg == WM_COPYDATA {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Mutex<Option<String>>;
                let cds = &*(lparam as *const RawCopyData);
                if !ptr.is_null() && cds.dw_data == CALLBACK_MAGIC && cds.cb_data > 0 {
                    let slice = std::slice::from_raw_parts(cds.lp_data, cds.cb_data as usize);
                    if let Ok(text) = std::str::from_utf8(slice) {
                        if let Ok(mut slot) = (*ptr).lock() {
                            *slot = Some(text.to_string());
                        }
                        return 1;
                    }
                }
                return 0;
            }
            if msg == WM_CLOSE {
                DestroyWindow(hwnd);
                return 0;
            }
            if msg == WM_DESTROY {
                windows_sys::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        let received: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let received_bg = Arc::clone(&received);
        let title = format!("HarborDock.D19.CallbackTest.{}", std::process::id());
        let title_bg = title.clone();
        let (tx, rx) = std::sync::mpsc::channel::<isize>();

        let handle = std::thread::spawn(move || {
            let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
            let class_w = wide(ACCOUNT_WINDOW_CLASS);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: class_w.as_ptr(),
                ..unsafe { std::mem::zeroed() }
            };
            unsafe { RegisterClassW(&wc) };
            let title_w = wide(&title_bg);
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_w.as_ptr(),
                    title_w.as_ptr(),
                    0,
                    0,
                    0,
                    1,
                    1,
                    0,
                    0,
                    hinst,
                    std::ptr::null(),
                )
            };
            let raw_ptr = Arc::as_ptr(&received_bg) as isize;
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr) };
            let _ = tx.send(hwnd);
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });

        let hwnd = rx.recv().expect("receiver window created");
        assert_ne!(hwnd, 0);
        let uri = "harbordock://login?code=d19_test_code&state=d19_test_state";
        let validated = validate_callback_uri(uri).unwrap();
        let receipt = win32_relay::relay_validated(&validated, Some(&title)).unwrap();
        assert!(receipt.delivered);
        assert_eq!(receipt.scheme, "harbordock");
        assert!(receipt.has_code);
        assert!(receipt.has_state);

        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        handle.join().unwrap();

        let got = received.lock().unwrap().clone();
        assert_eq!(got.as_deref(), Some(uri));
    }
}
