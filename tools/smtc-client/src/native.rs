use crate::{json, refusal, Request, Value};
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::Error,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
    },
    Win32::{
        Foundation::CloseHandle,
        System::{
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
    },
};
use windows_future::{AsyncStatus, IAsyncOperation};

pub(crate) struct Apartment;
impl Apartment {
    pub fn open() -> windows::core::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

// The Python owner has an additional process deadline for synchronous OS calls.
pub(crate) fn bounded<T: windows::core::RuntimeType>(
    operation: IAsyncOperation<T>,
) -> windows::core::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while operation.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return Err(Error::from_hresult(windows::core::HRESULT(
                0x800705B4u32 as i32,
            )));
        }
        thread::sleep(Duration::from_millis(10));
    }
    operation.GetResults()
}

fn error(stage: &str, error: Error, invoked: bool) -> Value {
    let code = error.code().0 as u32;
    let status = if matches!(
        code,
        0x80004001 | 0x80004002 | 0x80040154 | 0x8000000F | 0x80070032
    ) {
        "unsupported"
    } else if code == 0x80070005 {
        "unavailable"
    } else {
        "error"
    };
    json!({"status":status, "stage":stage, "hresult":format!("0x{code:08X}"), "api_invoked":invoked})
}

fn status_name(value: i32) -> &'static str {
    match value {
        0 => "Closed",
        1 => "Opened",
        2 => "Changing",
        3 => "Stopped",
        4 => "Playing",
        5 => "Paused",
        _ => "Unknown",
    }
}

fn source_match_kind(request: &Request, source: &str) -> Option<&'static str> {
    if source == request.source {
        return Some("exact_aumid");
    }
    if request.source == crate::PRODUCT {
        let expected = std::fs::canonicalize(request.product_exe.as_deref()?).ok()?;
        let native = std::path::Path::new(source);
        if source.eq_ignore_ascii_case(expected.file_name()?.to_str()?) {
            return Some(if product_process_verified(request) {
                "verified_running_product_executable_name"
            } else {
                "selected_product_executable_name"
            });
        }
        if !native.is_absolute() {
            return None;
        }
        let actual = std::fs::canonicalize(native).ok()?;
        return expected
            .to_string_lossy()
            .eq_ignore_ascii_case(&actual.to_string_lossy())
            .then_some("verified_product_executable_path");
    }
    // Unpackaged hidden fixtures can be identified by their executable path
    // instead of their Shell grouping ID. Accept only a deterministic sibling
    // copy made for this run. Product matching remains the exact public AUMID.
    let kind = if request.source == format!("HarborDesk.QA.SmtcFixture.{}", request.run_id) {
        "fixture"
    } else if request.source == format!("HarborDesk.QA.SmtcDecoy.{}", request.run_id) {
        "decoy"
    } else {
        return None;
    };
    let path = std::env::current_exe()
        .ok()?
        .parent()?
        .join(format!("{kind}-{}.exe", request.run_id));
    (source.eq_ignore_ascii_case(&path.to_string_lossy())
        || source.eq_ignore_ascii_case(path.file_name()?.to_str()?))
    .then_some("owned_fixture_executable")
}

fn product_process_verified(request: &Request) -> bool {
    let Some(pid) = request.product_pid else {
        return false;
    };
    let Some(expected) = request
        .product_exe
        .as_ref()
        .and_then(|p| std::fs::canonicalize(p).ok())
    else {
        return false;
    };
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buffer = [0u16; 32768];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        if result.is_err() {
            return false;
        }
        let actual = String::from_utf16_lossy(&buffer[..size as usize]);
        std::fs::canonicalize(actual).ok().is_some_and(|path| {
            path.to_string_lossy()
                .eq_ignore_ascii_case(&expected.to_string_lossy())
        })
    }
}

fn snapshot(session: &Session) -> windows::core::Result<Value> {
    let props = bounded(session.TryGetMediaPropertiesAsync()?)?;
    let info = session.GetPlaybackInfo()?;
    let controls = info.Controls()?;
    Ok(json!({
        "title":props.Title()?.to_string(),
        "state":status_name(info.PlaybackStatus()?.0),
        "buttons":{ "play":controls.IsPlayEnabled()?, "pause":controls.IsPauseEnabled()?,
            "next":controls.IsNextEnabled()?, "previous":controls.IsPreviousEnabled()?, "stop":controls.IsStopEnabled()? }
    }))
}

// Selection is kept separate so the same checks run again immediately before dispatch.
fn matches(request: &Request, value: &Value) -> bool {
    value["title"].as_str() == request.title.as_deref()
        && value["state"].as_str() == request.state.as_deref()
}

pub(crate) fn execute(request: &Request) -> Value {
    let _apartment = match Apartment::open() {
        Ok(value) => value,
        Err(e) => return error("RoInitialize", e, false),
    };
    let manager = match Manager::RequestAsync().and_then(bounded) {
        Ok(value) => value,
        Err(e) => return error("SessionManager.RequestAsync", e, false),
    };
    // The desktop broker can return the manager before its initial session
    // snapshot arrives. Keep this bounded and allow that first notification.
    thread::sleep(Duration::from_millis(500));
    let sessions = match manager.GetSessions() {
        Ok(value) => value,
        Err(e) => return error("GetSessions", e, false),
    };
    let size = match sessions.Size() {
        Ok(size) if size <= 128 => size,
        Ok(_) => return refusal("session_limit"),
        Err(e) => return error("GetSessions.Size", e, false),
    };
    let mut owned = Vec::new();
    let mut selected = Vec::new();
    let mut inaccessible = 0;
    let mut synthetic_other_source = 0;
    let mut synthetic_other_source_kinds = Vec::new();
    let mut owned_unknown_sources = Vec::new();
    let mut exact_source_count = 0;
    for index in 0..size {
        let session = match sessions.GetAt(index) {
            Ok(s) => s,
            Err(_) => {
                inaccessible += 1;
                continue;
            }
        };
        let source = match session.SourceAppUserModelId() {
            Ok(s) => s,
            Err(_) => {
                inaccessible += 1;
                continue;
            }
        };
        let identity_kind = source_match_kind(request, &source.to_string());
        if identity_kind.is_none() {
            if request.op == "observe" {
                if let Ok(value) = snapshot(&session) {
                    if value["title"]
                        .as_str()
                        .is_some_and(|s| request.owns_title(s))
                    {
                        synthetic_other_source += 1;
                        let raw = source.to_string();
                        let helper = std::env::current_exe().unwrap_or_default();
                        let kind = if raw.eq_ignore_ascii_case(&helper.to_string_lossy()) {
                            "client_executable_path"
                        } else if raw.eq_ignore_ascii_case(
                            helper
                                .file_name()
                                .unwrap_or_default()
                                .to_str()
                                .unwrap_or_default(),
                        ) {
                            "client_executable_name"
                        } else if raw.starts_with("HarborDesk.QA.") {
                            "other_fixture_aumid"
                        } else if raw.contains('\\') || raw.contains('/') {
                            "other_native_path"
                        } else {
                            "other_app_id"
                        };
                        synthetic_other_source_kinds.push(kind);
                        owned_unknown_sources.push(json!({"title":value["title"], "source":raw}));
                    }
                }
            }
            continue;
        }
        exact_source_count += 1;
        let mut value = match snapshot(&session) {
            Ok(v) => v,
            Err(e) => return error("Target.MediaProperties", e, false),
        };
        value["source_match_kind"] = json!(identity_kind);
        // Never print titles belonging to other runs, including other product windows.
        if !value["title"]
            .as_str()
            .is_some_and(|s| request.owns_title(s))
        {
            continue;
        }
        if matches(request, &value) {
            selected.push((session, value.clone()));
        }
        owned.push(value);
    }
    if request.op == "observe" {
        return json!({"status":"ok", "sessions":owned, "exact_source_count":exact_source_count,
            "synthetic_other_source_count":synthetic_other_source, "total_session_count":size,
            "synthetic_other_source_kinds":synthetic_other_source_kinds,
            "owned_unknown_sources":owned_unknown_sources,
            "inaccessible_count":inaccessible, "api_invoked":false});
    }
    if selected.len() != 1 || inaccessible != 0 {
        return json!({"status":"refused", "reason":if inaccessible != 0 {"incomplete_enumeration"} else {"not_unique_match"},
            "matched":selected.len(), "api_invoked":false});
    }
    let (session, _) = selected.pop().unwrap();
    if request.source == crate::PRODUCT && !product_process_verified(request) {
        return refusal("product_process_identity_not_verified");
    }
    if session
        .SourceAppUserModelId()
        .ok()
        .is_none_or(|s| source_match_kind(request, &s.to_string()).is_none())
    {
        return refusal("source_changed");
    }
    let fresh = match snapshot(&session) {
        Ok(v) => v,
        Err(e) => return error("Recheck.MediaProperties", e, false),
    };
    if !matches(request, &fresh) {
        return refusal("title_or_state_changed");
    }
    if fresh["buttons"][&request.op] != true {
        return json!({"status":"disabled", "api_invoked":false});
    }
    let outcome = match request.op.as_str() {
        "pause" => session.TryPauseAsync(),
        "play" => session.TryPlayAsync(),
        "next" => session.TrySkipNextAsync(),
        "previous" => session.TrySkipPreviousAsync(),
        "stop" => session.TryStopAsync(),
        _ => unreachable!(),
    };
    match outcome.and_then(bounded) {
        Ok(accepted) => json!({"status":"ok", "api_invoked":true, "accepted":accepted}),
        Err(e) => error("Session.TryControlAsync", e, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_title_and_state_both_required() {
        let r = Request {
            run_id: "012345abcdef".into(),
            source: crate::PRODUCT.into(),
            op: "pause".into(),
            title: Some("HD23-012345abcdef-A.wav".into()),
            state: Some("Playing".into()),
            product_exe: None,
            product_pid: None,
        };
        assert!(matches(&r, &json!({"title":r.title,"state":"Playing"})));
        assert!(!matches(&r, &json!({"title":r.title,"state":"Paused"})));
        assert!(!matches(&r, &json!({"title":"other","state":"Playing"})));
    }

    #[test]
    fn product_path_identity_requires_the_exact_existing_executable() {
        let exe = std::env::current_exe().unwrap();
        let r = Request {
            run_id: "012345abcdef".into(),
            source: crate::PRODUCT.into(),
            op: "observe".into(),
            title: None,
            state: None,
            product_exe: Some(exe.to_string_lossy().into_owned()),
            product_pid: Some(std::process::id()),
        };
        assert_eq!(source_match_kind(&r, crate::PRODUCT), Some("exact_aumid"));
        assert_eq!(
            source_match_kind(&r, &exe.to_string_lossy()),
            Some("verified_product_executable_path")
        );
        assert_eq!(
            source_match_kind(&r, exe.file_name().unwrap().to_str().unwrap()),
            Some("verified_running_product_executable_name")
        );
        assert_eq!(source_match_kind(&r, "C:\\Unrelated\\HarborDock.exe"), None);
        let mut gone = r.clone();
        gone.product_pid = None;
        assert!(!product_process_verified(&gone));
        // Still observe lingering same-title sessions after the process exits.
        assert_eq!(
            source_match_kind(&gone, exe.file_name().unwrap().to_str().unwrap()),
            Some("selected_product_executable_name")
        );
    }
}
