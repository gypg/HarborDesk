//! Fixed-origin asynchronous WinHTTP. Callback ownership is released by the
//! final HANDLE_CLOSING notification, including the outstanding read buffer.

use crate::{
    download::{ResumeRequest, StreamResult, StreamStart, TransferEvent},
    response::Body,
    FetchContext, Transport, TransportError, CATALOG_URL,
};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::{size_of, size_of_val},
    ptr::{null, null_mut},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use windows_sys::Win32::{Foundation::*, Networking::WinHttp::*};

const HOST: &str = "raw.githubusercontent.com";
const PATH: &str = "/gypg/HarborDesk/feature/night9-edge-search/docs/update-catalog.json";
const HTTPS_PORT: u16 = 443;
const READ_BYTES: usize = 4097;

fn enforce_tls_12_plus(session: *mut c_void) -> Result<(), TransportError> {
    let preferred = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
    let ok = unsafe {
        WinHttpSetOption(
            session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            (&preferred as *const u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let fallback = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
    if unsafe {
        WinHttpSetOption(
            session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            (&fallback as *const u32).cast(),
            size_of::<u32>() as u32,
        )
    } == 0
    {
        return Err(TransportError::Tls);
    }
    Ok(())
}

fn safe_header_value(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > 200
        || trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'\r' || b == b'\n')
    {
        None
    } else {
        Some(trimmed)
    }
}

/// Parses `Content-Range` for `206 Partial Content` (`bytes start-end/total`)
/// or `416 Range Not Satisfiable` (`bytes */total`).
fn parse_content_range(raw: &str) -> Result<(Option<(u64, u64)>, u64), String> {
    let rest = raw
        .trim()
        .strip_prefix("bytes ")
        .ok_or_else(|| "invalid Content-Range unit".to_string())?;
    let (range_part, total_part) = rest
        .split_once('/')
        .ok_or_else(|| "invalid Content-Range format".to_string())?;
    let total_part = total_part.trim();
    if total_part.is_empty() || !total_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid Content-Range total".into());
    }
    let total = total_part
        .parse::<u64>()
        .map_err(|_| "invalid Content-Range total")?;
    if total == 0 || total > harbor_update_installer::MAX_PACKAGE_BYTES {
        return Err("Content-Range total exceeds bound".into());
    }
    let range_part = range_part.trim();
    if range_part == "*" {
        return Ok((None, total));
    }
    let (start_s, end_s) = range_part
        .split_once('-')
        .ok_or_else(|| "invalid Content-Range span".to_string())?;
    if start_s.is_empty()
        || end_s.is_empty()
        || !start_s.bytes().all(|b| b.is_ascii_digit())
        || !end_s.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("invalid Content-Range span".into());
    }
    let start = start_s
        .parse::<u64>()
        .map_err(|_| "invalid Content-Range start")?;
    let end = end_s
        .parse::<u64>()
        .map_err(|_| "invalid Content-Range end")?;
    if start > end || end >= total {
        return Err("Content-Range bounds invalid".into());
    }
    Ok((Some((start, end)), total))
}

pub(crate) struct WinHttp;

impl Transport for WinHttp {
    fn fetch(&self, context: &FetchContext) -> Result<Vec<u8>, TransportError> {
        fetch(context)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

#[derive(Default)]
struct Events {
    completed: u32,
    bytes: u32,
    error: Option<u32>,
    closed: bool,
}

struct CallbackContext {
    events: Mutex<Events>,
    changed: Condvar,
    read: UnsafeCell<[u8; READ_BYTES]>,
    headers: Vec<u16>,
}

// There is exactly one outstanding WinHTTP operation. Only WinHTTP writes
// `read`; the owning worker reads it after READ_COMPLETE, before starting the
// next operation. Other callbacks access only `events`. The callback's own Arc
// keeps the buffer alive after cancellation until HANDLE_CLOSING.
unsafe impl Sync for CallbackContext {}

unsafe extern "system" fn callback(
    _handle: *mut c_void,
    context: usize,
    status: u32,
    info: *mut c_void,
    length: u32,
) {
    if context == 0 {
        return;
    }
    let ptr = context as *const CallbackContext;
    // The request reserves one Arc for WinHTTP before callbacks are enabled.
    // HANDLE_CLOSING is the final callback for this handle. Each in-flight
    // callback takes its own reference before that reserve can be released.
    Arc::increment_strong_count(ptr);
    let context = Arc::from_raw(ptr);
    {
        let mut events = context.events.lock().unwrap_or_else(|e| e.into_inner());
        match status {
            WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => events.closed = true,
            WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => {
                events.error = Some(
                    if !info.is_null() && length as usize == size_of::<WINHTTP_ASYNC_RESULT>() {
                        (*(info as *const WINHTTP_ASYNC_RESULT)).dwError
                    } else {
                        ERROR_WINHTTP_INTERNAL_ERROR
                    },
                );
            }
            WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
            | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
            | WINHTTP_CALLBACK_STATUS_READ_COMPLETE => {
                events.completed = status;
                events.bytes = length;
            }
            _ => {}
        }
    }
    context.changed.notify_all();
    if status == WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING {
        drop(Arc::from_raw(ptr));
    }
}

struct Request {
    handle: Handle,
    context: Arc<CallbackContext>,
}

impl Request {
    fn attach(handle: Handle) -> Result<Self, TransportError> {
        Self::attach_with_headers(
            handle,
            "Accept: application/json\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\n",
        )
    }

    fn attach_with_headers(handle: Handle, headers: &str) -> Result<Self, TransportError> {
        if handle.0.is_null() {
            return Err(last_error());
        }
        let context = Arc::new(CallbackContext {
            events: Mutex::new(Events::default()),
            changed: Condvar::new(),
            read: UnsafeCell::new([0; READ_BYTES]),
            headers: wide(headers),
        });
        let reserve = Arc::into_raw(context.clone());
        let value = reserve as usize;
        let attached = unsafe {
            if WinHttpSetOption(
                handle.0,
                WINHTTP_OPTION_CONTEXT_VALUE,
                (&value as *const usize).cast(),
                size_of::<usize>() as u32,
            ) == 0
            {
                false
            } else {
                let flags = WINHTTP_CALLBACK_FLAG_SENDREQUEST_COMPLETE
                    | WINHTTP_CALLBACK_FLAG_HEADERS_AVAILABLE
                    | WINHTTP_CALLBACK_FLAG_READ_COMPLETE
                    | WINHTTP_CALLBACK_FLAG_REQUEST_ERROR
                    | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;
                let previous = WinHttpSetStatusCallback(handle.0, Some(callback), flags, 0);
                previous.map(|f| f as usize) != Some(usize::MAX)
            }
        };
        if !attached {
            let error = last_error();
            // No callback was installed, so the reserve is ours to release.
            unsafe { drop(Arc::from_raw(reserve)) };
            return Err(error);
        }
        Ok(Self { handle, context })
    }

    fn option(&self, option: u32, value: u32) -> Result<(), TransportError> {
        if unsafe {
            WinHttpSetOption(
                self.handle.0,
                option,
                (&value as *const u32).cast(),
                size_of::<u32>() as u32,
            )
        } == 0
        {
            Err(last_error())
        } else {
            Ok(())
        }
    }

    fn begin(&self, context: &FetchContext) -> Result<(), TransportError> {
        context.remaining()?;
        let mut events = self
            .context
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        events.completed = 0;
        events.bytes = 0;
        events.error = None;
        Ok(())
    }

    fn await_event(
        &self,
        started: BOOL,
        expected: u32,
        context: &FetchContext,
    ) -> Result<u32, TransportError> {
        if started == 0 {
            let error = unsafe { GetLastError() };
            if error != ERROR_IO_PENDING {
                return Err(classify(error));
            }
        }
        let mut events = self
            .context
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            let remaining = context.remaining()?;
            if let Some(error) = events.error {
                return Err(classify(error));
            }
            if events.closed {
                return Err(TransportError::Cancelled);
            }
            if events.completed == expected {
                return Ok(events.bytes);
            }
            let (next, _) = self
                .context
                .changed
                .wait_timeout(events, remaining.min(Duration::from_millis(20)))
                .unwrap_or_else(|e| e.into_inner());
            events = next;
        }
    }

    fn status(&self) -> Result<u32, TransportError> {
        let mut code = 0u32;
        let mut size = size_of::<u32>() as u32;
        if unsafe {
            WinHttpQueryHeaders(
                self.handle.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut code as *mut u32).cast(),
                &mut size,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(code)
    }

    fn header(&self, name: u32) -> Result<Option<String>, TransportError> {
        let mut text = [0u16; 128];
        let mut size = size_of_val(&text) as u32;
        let mut index = 0;
        if unsafe {
            WinHttpQueryHeaders(
                self.handle.0,
                name,
                null(),
                text.as_mut_ptr().cast(),
                &mut size,
                &mut index,
            )
        } == 0
        {
            let error = unsafe { GetLastError() };
            return if error == ERROR_WINHTTP_HEADER_NOT_FOUND {
                Ok(None)
            } else {
                Err(TransportError::InvalidResponse)
            };
        }
        let length = text
            .iter()
            .position(|&c| c == 0)
            .ok_or(TransportError::InvalidResponse)?;
        let value =
            String::from_utf16(&text[..length]).map_err(|_| TransportError::InvalidResponse)?;
        // Multiple length/encoding fields are ambiguous; do not silently take
        // the first. Native redirects are disabled before any request is sent.
        let mut extra = [0u16; 128];
        size = size_of_val(&extra) as u32;
        if unsafe {
            WinHttpQueryHeaders(
                self.handle.0,
                name,
                null(),
                extra.as_mut_ptr().cast(),
                &mut size,
                &mut index,
            )
        } != 0
            || unsafe { GetLastError() } != ERROR_WINHTTP_HEADER_NOT_FOUND
        {
            return Err(TransportError::InvalidResponse);
        }
        Ok(Some(value))
    }

    fn verify_url(&self, expected: &str) -> Result<(), TransportError> {
        let mut text = [0u16; 512];
        let mut bytes = size_of_val(&text) as u32;
        if unsafe {
            WinHttpQueryOption(
                self.handle.0,
                WINHTTP_OPTION_URL,
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        } == 0
        {
            return Err(TransportError::InvalidResponse);
        }
        let length = text
            .iter()
            .position(|&c| c == 0)
            .ok_or(TransportError::InvalidResponse)?;
        let actual =
            String::from_utf16(&text[..length]).map_err(|_| TransportError::InvalidResponse)?;
        if actual != expected {
            return Err(TransportError::Redirect);
        }
        Ok(())
    }
}

fn fetch(context: &FetchContext) -> Result<Vec<u8>, TransportError> {
    context.remaining()?;
    let agent = wide("HarborDock-UpdatePanel/1 (WinHTTP)");
    let session = Handle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            WINHTTP_FLAG_ASYNC,
        )
    });
    if session.0.is_null() {
        return Err(last_error());
    }
    enforce_tls_12_plus(session.0)?;
    if unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000) } == 0 {
        return Err(last_error());
    }
    let connection =
        Handle(unsafe { WinHttpConnect(session.0, wide(HOST).as_ptr(), HTTPS_PORT, 0) });
    if connection.0.is_null() {
        return Err(last_error());
    }
    let request = Request::attach(Handle(unsafe {
        WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(PATH).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    }))?;
    request.option(
        WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    )?;
    request.option(
        WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
    )?;
    request.option(
        WINHTTP_OPTION_AUTOLOGON_POLICY,
        WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
    )?;
    request.option(WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 16 * 1024)?;

    request.begin(context)?;
    let started = unsafe {
        WinHttpSendRequest(
            request.handle.0,
            request.context.headers.as_ptr(),
            u32::MAX,
            null(),
            0,
            0,
            Arc::as_ptr(&request.context) as usize,
        )
    };
    request.await_event(
        started,
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE,
        context,
    )?;
    request.begin(context)?;
    let started = unsafe { WinHttpReceiveResponse(request.handle.0, null_mut()) };
    request.await_event(started, WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE, context)?;
    request.verify_url(CATALOG_URL)?;
    let status = request.status()?;
    // Reject non-200 before inspecting or allocating response data.
    Body::new(status, None)?;
    let length = request.header(WINHTTP_QUERY_CONTENT_LENGTH)?;
    let mut body = Body::new(status, length.as_deref())?;
    if request
        .header(WINHTTP_QUERY_CONTENT_ENCODING)?
        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err(TransportError::InvalidResponse);
    }
    loop {
        request.begin(context)?;
        let started = unsafe {
            WinHttpReadData(
                request.handle.0,
                request.context.read.get().cast(),
                READ_BYTES as u32,
                null_mut(),
            )
        };
        let count =
            request.await_event(started, WINHTTP_CALLBACK_STATUS_READ_COMPLETE, context)? as usize;
        if count > READ_BYTES {
            return Err(TransportError::InvalidResponse);
        }
        if count == 0 {
            break;
        }
        // READ_COMPLETE has finished writing, and no next read has started.
        let bytes = unsafe { &(&*request.context.read.get())[..count] };
        body.push(bytes)?;
    }
    context.remaining()?;
    body.finish()
}

fn classify(error: u32) -> TransportError {
    match error {
        ERROR_WINHTTP_TIMEOUT => TransportError::Timeout,
        ERROR_WINHTTP_SECURE_FAILURE => TransportError::Tls,
        ERROR_WINHTTP_OPERATION_CANCELLED => TransportError::Cancelled,
        _ => TransportError::Network(error),
    }
}

fn last_error() -> TransportError {
    classify(unsafe { GetLastError() })
}

/// Production callers can only pass a Download obtained from the strictly
/// validated Offer. Test-only loopback uses the identical WinHTTP stream path.
pub(crate) fn download(
    download: &harbor_update_catalog::Download,
    context: &FetchContext,
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    download_resumable(download, &ResumeRequest::default(), context, |event| match event {
        TransferEvent::Start(_) => Ok(()),
        TransferEvent::Chunk(bytes) => sink(bytes),
    })
    .map(|r| r.bytes_written)
}

pub(crate) fn download_resumable(
    download: &harbor_update_catalog::Download,
    resume: &ResumeRequest,
    context: &FetchContext,
    on_event: impl FnMut(TransferEvent<'_>) -> Result<(), String>,
) -> Result<StreamResult, String> {
    let path = download
        .url()
        .strip_prefix("https://raw.githubusercontent.com")
        .ok_or("download origin refused")?;
    stream_resumable(
        HOST,
        443,
        path,
        true,
        download.url(),
        resume,
        context,
        on_event,
    )
}

#[allow(clippy::too_many_arguments)]
fn stream_resumable(
    host: &str,
    port: u16,
    path: &str,
    secure: bool,
    expected: &str,
    resume: &ResumeRequest,
    context: &FetchContext,
    mut on_event: impl FnMut(TransferEvent<'_>) -> Result<(), String>,
) -> Result<StreamResult, String> {
    let mut perform = || -> Result<StreamResult, String> {
        context.remaining().map_err(|e| e.to_string())?;
        let session = Handle(unsafe {
            WinHttpOpen(
                wide("HarborDock-VerifiedDownload/1").as_ptr(),
                if secure {
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
                } else {
                    WINHTTP_ACCESS_TYPE_NO_PROXY
                },
                null(),
                null(),
                WINHTTP_FLAG_ASYNC,
            )
        });
        if session.0.is_null() {
            return Err(last_error().to_string());
        }
        if secure {
            enforce_tls_12_plus(session.0).map_err(|e| e.to_string())?;
        }
        if unsafe { WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000) } == 0 {
            return Err(last_error().to_string());
        }
        let connection = Handle(unsafe { WinHttpConnect(session.0, wide(host).as_ptr(), port, 0) });
        if connection.0.is_null() {
            return Err(last_error().to_string());
        }
        let mut req_headers = String::from(
            "Accept: application/octet-stream, */*\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\n",
        );
        if resume.offset > 0 {
            req_headers.push_str(&format!("Range: bytes={}-\r\n", resume.offset));
            if let Some(etag) = resume.etag.as_deref().and_then(safe_header_value) {
                req_headers.push_str(&format!("If-Range: {etag}\r\n"));
            } else if let Some(lm) = resume.last_modified.as_deref().and_then(safe_header_value) {
                req_headers.push_str(&format!("If-Range: {lm}\r\n"));
            }
        }
        let request = Request::attach_with_headers(
            Handle(unsafe {
                WinHttpOpenRequest(
                    connection.0,
                    wide("GET").as_ptr(),
                    wide(path).as_ptr(),
                    null(),
                    null(),
                    null(),
                    if secure { WINHTTP_FLAG_SECURE } else { 0 },
                )
            }),
            &req_headers,
        )
        .map_err(|e| e.to_string())?;
        for (option, value) in [
            (
                WINHTTP_OPTION_REDIRECT_POLICY,
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
            ),
            (
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
            ),
            (
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
            ),
            (WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 16 * 1024),
        ] {
            request.option(option, value).map_err(|e| e.to_string())?;
        }
        request.begin(context).map_err(|e| e.to_string())?;
        let sent = unsafe {
            WinHttpSendRequest(
                request.handle.0,
                request.context.headers.as_ptr(),
                u32::MAX,
                null(),
                0,
                0,
                Arc::as_ptr(&request.context) as usize,
            )
        };
        request
            .await_event(sent, WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE, context)
            .map_err(|e| e.to_string())?;
        request.begin(context).map_err(|e| e.to_string())?;
        request
            .await_event(
                unsafe { WinHttpReceiveResponse(request.handle.0, null_mut()) },
                WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE,
                context,
            )
            .map_err(|e| e.to_string())?;
        request.verify_url(expected).map_err(|e| e.to_string())?;
        let status = request.status().map_err(|e| e.to_string())?;
        if (300..400).contains(&status) {
            return Err("download redirect refused".into());
        }
        if request
            .header(WINHTTP_QUERY_CONTENT_ENCODING)
            .map_err(|e| e.to_string())?
            .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
        {
            return Err("encoded package refused".into());
        }
        let etag = request
            .header(WINHTTP_QUERY_ETAG)
            .ok()
            .flatten()
            .and_then(|v| safe_header_value(&v).map(str::to_owned));
        let last_modified = request
            .header(WINHTTP_QUERY_LAST_MODIFIED)
            .ok()
            .flatten()
            .and_then(|v| safe_header_value(&v).map(str::to_owned));
        let content_length = request
            .header(WINHTTP_QUERY_CONTENT_LENGTH)
            .map_err(|e| e.to_string())?
            .map(|v| {
                if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
                    v.parse::<u64>().map_err(|_| "invalid package length")
                } else {
                    Err("invalid package length")
                }
            })
            .transpose()?;

        let (resumed, base_offset, expected_part_len, total_length) = match status {
            200 => {
                if content_length
                    .is_some_and(|n| n == 0 || n > harbor_update_installer::MAX_PACKAGE_BYTES)
                {
                    return Err("package length exceeds bound".into());
                }
                (false, 0u64, content_length, content_length)
            }
            206 => {
                if resume.offset == 0 {
                    return Err("unexpected HTTP 206 without Range".into());
                }
                if let (Some(want), Some(got)) = (resume.etag.as_deref(), etag.as_deref()) {
                    if want != got {
                        return Err("resume ETag mismatch on HTTP 206".into());
                    }
                }
                let raw_range = request
                    .header(WINHTTP_QUERY_CONTENT_RANGE)
                    .map_err(|e| e.to_string())?
                    .ok_or("missing Content-Range on HTTP 206")?;
                let (span, total) = parse_content_range(&raw_range)?;
                let (start, end) = span.ok_or("invalid Content-Range span on HTTP 206")?;
                if start != resume.offset || end + 1 != total {
                    return Err("Content-Range does not match requested offset".into());
                }
                let part_len = end - start + 1;
                if content_length.is_some_and(|cl| cl != part_len) {
                    return Err("Content-Length does not match Content-Range".into());
                }
                (true, resume.offset, Some(part_len), Some(total))
            }
            416 if resume.offset > 0 => {
                if let Some(raw_range) = request
                    .header(WINHTTP_QUERY_CONTENT_RANGE)
                    .map_err(|e| e.to_string())?
                {
                    if let Ok((None, total)) = parse_content_range(&raw_range) {
                        if total == resume.offset {
                            on_event(TransferEvent::Start(StreamStart {
                                resumed: true,
                                total_length: Some(total),
                                etag: etag.clone(),
                                last_modified: last_modified.clone(),
                            }))?;
                            return Ok(StreamResult {
                                bytes_written: 0,
                                total_length: Some(total),
                                resumed: true,
                                etag,
                                last_modified,
                            });
                        }
                    }
                }
                return Err("download range mismatch (HTTP 416)".into());
            }
            _ => return Err(format!("download HTTP {status}")),
        };

        on_event(TransferEvent::Start(StreamStart {
            resumed,
            total_length,
            etag: etag.clone(),
            last_modified: last_modified.clone(),
        }))?;

        let mut received = 0u64;
        loop {
            request.begin(context).map_err(|e| e.to_string())?;
            let count = request
                .await_event(
                    unsafe {
                        WinHttpReadData(
                            request.handle.0,
                            request.context.read.get().cast(),
                            READ_BYTES as u32,
                            null_mut(),
                        )
                    },
                    WINHTTP_CALLBACK_STATUS_READ_COMPLETE,
                    context,
                )
                .map_err(|e| e.to_string())? as usize;
            if count > READ_BYTES {
                return Err("invalid read count".into());
            }
            if count == 0 {
                break;
            }
            received += count as u64;
            let total_so_far = base_offset
                .checked_add(received)
                .ok_or("package body exceeds bound")?;
            if total_so_far > harbor_update_installer::MAX_PACKAGE_BYTES
                || expected_part_len.is_some_and(|n| received > n)
            {
                return Err("package body exceeds bound".into());
            }
            on_event(TransferEvent::Chunk(unsafe {
                &(&*request.context.read.get())[..count]
            }))?;
        }
        context.remaining().map_err(|e| e.to_string())?;
        if received == 0 || expected_part_len.is_some_and(|n| n != received) {
            return Err("package truncated".into());
        }
        Ok(StreamResult {
            bytes_written: received,
            total_length: total_length.or(Some(base_offset + received)),
            resumed,
            etag,
            last_modified,
        })
    };
    perform()
}

#[cfg(any(test, feature = "qa-loopback"))]
pub(crate) fn loopback(
    port: u16,
    context: &FetchContext,
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    loopback_resumable(port, &ResumeRequest::default(), context, |event| match event {
        TransferEvent::Start(_) => Ok(()),
        TransferEvent::Chunk(bytes) => sink(bytes),
    })
    .map(|r| r.bytes_written)
}

#[cfg(any(test, feature = "qa-loopback"))]
pub(crate) fn loopback_resumable(
    port: u16,
    resume: &ResumeRequest,
    context: &FetchContext,
    on_event: impl FnMut(TransferEvent<'_>) -> Result<(), String>,
) -> Result<StreamResult, String> {
    stream_resumable(
        "127.0.0.1",
        port,
        "/package",
        false,
        &format!("http://127.0.0.1:{port}/package"),
        resume,
        context,
        on_event,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_endpoint_is_exact_https_host_path_and_port() {
        assert_eq!(format!("https://{HOST}{PATH}"), CATALOG_URL);
        assert_eq!(HTTPS_PORT, 443);
        assert_eq!(WINHTTP_OPTION_REDIRECT_POLICY_NEVER, 0);
    }

    #[test]
    fn callback_reserve_keeps_read_buffer_until_final_close() {
        let context = Arc::new(CallbackContext {
            events: Mutex::new(Events::default()),
            changed: Condvar::new(),
            read: UnsafeCell::new([0; READ_BYTES]),
            headers: Vec::new(),
        });
        let weak = Arc::downgrade(&context);
        let reserve = Arc::into_raw(context.clone());
        drop(context);
        unsafe {
            callback(
                null_mut(),
                reserve as usize,
                WINHTTP_CALLBACK_STATUS_READ_COMPLETE,
                null_mut(),
                7,
            )
        };
        assert_eq!(weak.upgrade().unwrap().events.lock().unwrap().bytes, 7);
        unsafe {
            callback(
                null_mut(),
                reserve as usize,
                WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING,
                null_mut(),
                0,
            )
        };
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn real_winhttp_request_close_releases_callback_without_sending_network_io() {
        for _ in 0..32 {
            let session = Handle(unsafe {
                WinHttpOpen(
                    wide("HarborDock-UpdatePanel-HiddenCheck").as_ptr(),
                    WINHTTP_ACCESS_TYPE_NO_PROXY,
                    null(),
                    null(),
                    WINHTTP_FLAG_ASYNC,
                )
            });
            assert!(!session.0.is_null());
            // Connect/OpenRequest only construct handles. No SendRequest is
            // issued here, so this release test has no DNS/network traffic.
            let connection =
                Handle(unsafe { WinHttpConnect(session.0, wide(HOST).as_ptr(), HTTPS_PORT, 0) });
            assert!(!connection.0.is_null());
            let request = Request::attach(Handle(unsafe {
                WinHttpOpenRequest(
                    connection.0,
                    wide("GET").as_ptr(),
                    wide(PATH).as_ptr(),
                    null(),
                    null(),
                    null(),
                    WINHTTP_FLAG_SECURE,
                )
            }))
            .unwrap();
            request
                .option(
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
                )
                .unwrap();
            request.verify_url(CATALOG_URL).unwrap();
            request
                .option(
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION,
                )
                .unwrap();
            request
                .option(
                    WINHTTP_OPTION_AUTOLOGON_POLICY,
                    WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
                )
                .unwrap();
            request
                .option(WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 16 * 1024)
                .unwrap();
            let weak = Arc::downgrade(&request.context);
            drop(request);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while weak.upgrade().is_some() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "WinHTTP HANDLE_CLOSING did not release the callback reserve"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}
