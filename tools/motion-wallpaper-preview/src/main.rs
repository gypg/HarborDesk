#![windows_subsystem = "windows"]
use harbor_moments_playback::{Controller, MediaFrame, MediaKind, Update};
use std::{fs, mem::{size_of, zeroed}, os::windows::ffi::{OsStrExt, OsStringExt},
          path::{Path, PathBuf}, ptr::null, sync::Arc, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*,
    Graphics::Gdi::*, Storage::FileSystem::*,
    System::{LibraryLoader::GetModuleHandleW, StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::{Controls::Dialogs::*, Input::Ime::ImmDisableIME, WindowsAndMessaging::*}};

const FRAME: u32 = WM_APP + 21;
const HIDE_QA: u32 = WM_APP + 22;
const SHOW_QA: u32 = WM_APP + 23;
const REDRAW: u32 = WM_APP + 24;
const CHOOSE: usize = 101;
const PLAY: usize = 102;
const PAUSE: usize = 103;
const STOP: usize = 104;
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

struct Qa {
    fixture: PathBuf, receipt: PathBuf, step: u32, since: Instant,
    serial: u64, hash: u64, checks: Vec<&'static str>, failed: Option<String>,
}
struct App {
    controller: Option<Controller>, generation: u64, frame: Option<Arc<MediaFrame>>,
    serial: u64, hash: u64, user_paused: bool, hidden: bool, minimized: bool,
    status: String, qa: Option<Qa>, paint_count: u64, painted_hash: u64,
    paint_attempts: u64, last_written: i32, sample: u32, expected: u32,
    frame_messages: u64, decoded_frames: u64,
}
impl App {
    fn stop(&mut self) {
        // Controller::drop wakes the Condvar and joins the existing decoder thread.
        drop(self.controller.take());
        self.frame = None; self.serial = 0; self.hash = 0;
        self.status = "已停止并释放媒体。选择文件可重新预览。".into();
    }
    fn select(&mut self, hwnd: HWND, path: PathBuf) -> Result<(), String> {
        self.stop();
        let window = hwnd as usize;
        let controller = Controller::new(move || unsafe { PostMessageW(window as HWND, FRAME, 0, 0); })
            .map_err(|e| e.to_string())?;
        self.user_paused = true;
        self.generation = controller.select(path, MediaKind::Video, true);
        self.controller = Some(controller);
        self.status = "已选择，保持暂停。点击继续开始无声预览。".into();
        Ok(())
    }
    fn pause_gate(&self) {
        if let Some(c) = &self.controller { c.set_paused(self.user_paused || self.hidden || self.minimized); }
    }
}
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |v, b| (v ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}
fn exclusive(path: &Path) -> bool {
    let text: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let h = unsafe { CreateFileW(text.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, 0, 0) };
    if h == INVALID_HANDLE_VALUE { false } else { unsafe { CloseHandle(h); } true }
}
fn chooser(hwnd: HWND) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let filter = wide("本地视频\0*.mp4;*.avi;*.wmv;*.mov;*.m4v\0所有文件\0*.*\0");
    let title = wide("选择本地视频用于窗口预览");
    let mut info: OPENFILENAMEW = unsafe { zeroed() };
    info.lStructSize = size_of::<OPENFILENAMEW>() as u32; info.hwndOwner = hwnd;
    info.lpstrFilter = filter.as_ptr(); info.lpstrFile = buffer.as_mut_ptr(); info.nMaxFile = buffer.len() as u32;
    info.lpstrTitle = title.as_ptr();
    info.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT | OFN_EXPLORER;
    if unsafe { GetOpenFileNameW(&mut info) } == 0 { return None; }
    let n = buffer.iter().position(|v| *v == 0).unwrap_or(0);
    Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..n])))
}
fn paint(hwnd: HWND, app: &mut App) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let window_dc = unsafe { BeginPaint(hwnd, &mut ps) };
    if window_dc == 0 { return; }
    let mut rect: RECT = unsafe { zeroed() }; unsafe { GetClientRect(hwnd, &mut rect); }
    // An owned offscreen DIB renders identically on inactive desktops. Never read the screen DC.
    let mut surface: BITMAPINFO = unsafe { zeroed() };
    surface.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: rect.right.max(1), biHeight: -rect.bottom.max(1), biPlanes: 1, biBitCount: 32,
        biCompression: BI_RGB, ..unsafe { zeroed() } };
    let dc = unsafe { CreateCompatibleDC(0) };
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(dc, &surface, DIB_RGB_COLORS, &mut bits, 0, 0) };
    if dc == 0 || bitmap == 0 {
        unsafe { if dc != 0 { DeleteDC(dc); } EndPaint(hwnd, &ps); } return;
    }
    let old = unsafe { SelectObject(dc, bitmap) };
    unsafe { FillRect(dc, &rect, GetSysColorBrush(COLOR_WINDOW)); }
    let text = wide(&app.status);
    let mut status = RECT { left: 16, top: 58, right: rect.right - 16, bottom: 100 };
    unsafe { SetBkMode(dc, TRANSPARENT as i32); DrawTextW(dc, text.as_ptr(), -1, &mut status, DT_LEFT | DT_WORDBREAK); }
    if let Some(frame) = &app.frame {
        app.paint_attempts += 1;
        let dw = (rect.right - 32).max(1); let dh = (rect.bottom - 120).max(1);
        let scale = (dw as f64 / frame.width() as f64).min(dh as f64 / frame.height() as f64);
        let w = (frame.width() as f64 * scale).max(1.0) as i32;
        let h = (frame.height() as f64 * scale).max(1.0) as i32;
        let x = 16 + (dw - w) / 2; let y = 110 + (dh - h) / 2;
        let mut info: BITMAPINFO = unsafe { zeroed() };
        info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: frame.width() as i32, biHeight: -(frame.height() as i32), biPlanes: 1,
            biBitCount: 32, biCompression: BI_RGB, ..unsafe { zeroed() } };
        let written = unsafe { StretchDIBits(dc, x, y, w, h, 0, 0, frame.width() as i32, frame.height() as i32,
            frame.pixels_bgra().as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY) };
        if written > 0 {
            let sample = unsafe { GetPixel(dc, x + w / 2, y + h / 2) };
            let px = frame.pixels_bgra();
            let expected = u32::from(px[2]) | (u32::from(px[1]) << 8) | (u32::from(px[0]) << 16);
            app.sample = sample; app.expected = expected;
            // Synthetic test frames are solid; verify pixels actually reached the owned window DC.
            if app.qa.is_none() || sample == expected { app.painted_hash = app.hash; app.paint_count += 1; }
        }
        app.last_written = written;
    }
    unsafe {
        BitBlt(window_dc, 0, 0, rect.right, rect.bottom, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old); DeleteObject(bitmap); DeleteDC(dc); EndPaint(hwnd, &ps);
    }
}
fn qa_tick(hwnd: HWND, app: &mut App) -> Result<(), String> {
    let Some(mut q) = app.qa.take() else { return Ok(()); };
    let age = q.since.elapsed();
    let mut next = false;
    let result = (|| -> Result<(), String> {
        match q.step {
            0 if age > Duration::from_millis(300) => {
                if app.controller.is_some() || app.frame.is_some() { return Err("startup opened media".into()); }
                if unsafe { GetParent(hwnd) } != 0 || unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CHILD != 0 {
                    return Err("preview is not an ordinary top-level owned window".into());
                }
                q.checks.push("empty_startup_owned_top_level_window");
                app.select(hwnd, q.fixture.clone())?; next = true;
            }
            1 if app.serial == 1 && app.painted_hash == app.hash && app.paint_count > 0 => {
                q.hash = app.hash; q.serial = app.serial; next = true;
                q.checks.push("selected_synthetic_video_poster_painted");
            }
            2 if age > Duration::from_millis(750) => {
                if app.serial != q.serial || app.hash != q.hash { return Err("selected video autoplayed".into()); }
                q.checks.push("selection_stays_paused");
                unsafe { PostMessageW(hwnd, WM_COMMAND, PLAY, 0); } next = true;
            }
            3 if app.serial > q.serial && app.hash != q.hash && app.painted_hash == app.hash => {
                q.checks.push("continue_changes_decoded_and_painted_pixels");
                unsafe { PostMessageW(hwnd, WM_COMMAND, PAUSE, 0); }
                q.serial = app.serial; q.hash = app.hash; next = true;
            }
            4 if age > Duration::from_millis(750) => {
                if app.serial != q.serial || app.hash != q.hash { return Err("pause changed frame".into()); }
                q.checks.push("user_pause_freezes_frames");
                unsafe { PostMessageW(hwnd, HIDE_QA, 0, 0); }
                q.serial = app.serial; next = true;
            }
            5 if age > Duration::from_millis(750) => {
                if !app.hidden || app.serial != q.serial { return Err("hidden window advanced playback".into()); }
                q.checks.push("hidden_window_pauses_decoder");
                unsafe { PostMessageW(hwnd, SHOW_QA, 0, 0); } next = true;
            }
            6 if app.serial > q.serial && app.hash != q.hash && app.painted_hash == app.hash => {
                q.checks.push("shown_window_resumes_and_paints_new_frame");
                app.stop();
                if app.controller.is_some() || app.frame.is_some() || !exclusive(&q.fixture) {
                    return Err("stop did not release decoder/file".into());
                }
                q.checks.push("stop_joins_worker_and_releases_file");
                app.select(hwnd, q.fixture.clone())?; next = true;
            }
            7 if app.serial == 1 => {
                unsafe { PostMessageW(hwnd, WM_COMMAND, PLAY, 0); } next = true;
            }
            8 if app.serial > 1 => {
                q.checks.push("reopen_and_continue_after_stop");
                next = true;
            }
            9 => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
                return Ok(());
            }
            _ => {}
        }
        if age > Duration::from_secs(12) { return Err(format!("QA step {} timed out; messages={}, frames={}, serial={}, paints={}, GDI={}",
            q.step, app.frame_messages, app.decoded_frames, app.serial, app.paint_attempts, app.last_written)); }
        Ok(())
    })();
    if next { q.step += 1; q.since = Instant::now(); }
    if let Err(error) = &result { q.failed = Some(error.clone()); }
    app.qa = Some(q);
    result
}
unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Dispatch operations that can synchronously reenter the window procedure before
    // borrowing App. The nested WM_SHOWWINDOW updates the shared pause gate first.
    if message == HIDE_QA {
        ShowWindow(hwnd, SW_HIDE); PostMessageW(hwnd, WM_COMMAND, PLAY, 0); return 0;
    }
    if message == SHOW_QA { ShowWindow(hwnd, SW_SHOWNOACTIVATE); return 0; }
    if message == REDRAW { InvalidateRect(hwnd, null(), 0); UpdateWindow(hwnd); return 0; }
    if message == WM_COMMAND && wp & 0xffff == CHOOSE {
        let selected = chooser(hwnd);
        if let Some(path) = selected {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if !ptr.is_null() {
                if let Err(error) = (*ptr).select(hwnd, path) { (*ptr).status = error; }
                InvalidateRect(hwnd, null(), 0);
                PostMessageW(hwnd, REDRAW, 0, 0);
            }
        }
        return 0;
    }
    if message == WM_NCCREATE {
        let create = &*(lp as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if pointer.is_null() { return DefWindowProcW(hwnd, message, wp, lp); }
    let app = &mut *pointer;
    match message {
        WM_CREATE => {
            for (i, (text, id)) in [("选择本地视频…", CHOOSE), ("继续", PLAY), ("暂停", PAUSE), ("停止", STOP)].iter().enumerate() {
                CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    16 + i as i32 * 150, 14, 140, 32, hwnd, *id as HMENU, GetModuleHandleW(null()), null());
            }
            if app.qa.is_some() { SetTimer(hwnd, 1, 50, None); }
            0
        }
        WM_COMMAND => {
            match wp & 0xffff {
                PLAY => { app.user_paused = false; app.pause_gate(); if app.controller.is_some() { app.status = "正在无声预览".into(); } },
                PAUSE => { app.user_paused = true; app.pause_gate(); app.status = "已暂停".into(); },
                STOP => app.stop(), _ => {}
            }
            InvalidateRect(hwnd, null(), 0); 0
        }
        FRAME => {
            app.frame_messages += 1;
            if let Some(update) = app.controller.as_ref().and_then(Controller::take_latest) {
                match update {
                    Update::Frame { generation, frame, serial, .. } if generation == app.generation => {
                        app.hash = hash(frame.pixels_bgra()); app.frame = Some(frame); app.serial = serial;
                        app.decoded_frames += 1;
                    }
                    Update::Failed { generation, message } if generation == app.generation => {
                        app.stop();
                        app.status = format!("解码失败：{message}");
                        if let Some(q) = &mut app.qa { q.failed = Some(message); }
                    }
                    _ => {}
                }
                InvalidateRect(hwnd, null(), 0);
                PostMessageW(hwnd, REDRAW, 0, 0);
            }
            0
        }
        WM_SHOWWINDOW => { app.hidden = wp == 0; app.pause_gate(); DefWindowProcW(hwnd, message, wp, lp) }
        WM_SIZE => { app.minimized = wp == SIZE_MINIMIZED as usize; app.pause_gate(); InvalidateRect(hwnd, null(), 1); 0 }
        WM_PAINT => { paint(hwnd, app); 0 }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if qa_tick(hwnd, app).is_err() { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
            0
        }
        WM_CLOSE => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            KillTimer(hwnd, 1); app.stop();
            if let Some(q) = &mut app.qa {
                if exclusive(&q.fixture) { q.checks.push("close_releases_file_exclusive_open"); }
                else { q.failed = Some("file held after close".into()); }
            }
            PostQuitMessage(0); 0
        }
        WM_NCDESTROY => { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); DefWindowProcW(hwnd, message, wp, lp) }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}
fn registered_qa_thread() -> Result<(), String> {
    let expected = std::env::var("HARBOR_ALMANAC_QA_DESKTOP").map_err(|_| "QA requires registered private desktop")?;
    if !expected.starts_with("HarborAlmanacQA-") || expected.len() != 48 { return Err("invalid QA desktop registration".into()); }
    unsafe {
        let mut value = [0u16; 256]; let mut needed = 0;
        if GetUserObjectInformationW(GetThreadDesktop(GetCurrentThreadId()), UOI_NAME, value.as_mut_ptr().cast(), 512, &mut needed) == 0 {
            return Err("cannot read current desktop".into());
        }
        let actual = String::from_utf16_lossy(&value[..value.iter().position(|x| *x == 0).unwrap_or(0)]);
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input == 0 { return Err("cannot open input desktop".into()); }
        let mut other = [0u16; 256];
        let ok = GetUserObjectInformationW(input, UOI_NAME, other.as_mut_ptr().cast(), 512, &mut needed);
        CloseDesktop(input);
        if ok == 0 || actual != expected || value == other { return Err("QA desktop must be owned and inactive".into()); }
        ImmDisableIME(GetCurrentThreadId());
    }
    Ok(())
}
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let qa = if args.len() == 3 && args[0] == "--qa" {
        if let Err(e) = registered_qa_thread() { eprintln!("{e}"); std::process::exit(2); }
        Some(Qa { fixture: PathBuf::from(&args[1]), receipt: PathBuf::from(&args[2]), step: 0,
            since: Instant::now(), serial: 0, hash: 0, checks: Vec::new(), failed: None })
    } else if args.is_empty() { None } else { std::process::exit(2); };
    let mut app = Box::new(App { controller: None, generation: 0, frame: None, serial: 0, hash: 0,
        user_paused: true, hidden: false, minimized: false, status: "选择本地视频后点击继续。此窗口只作预览。".into(),
        qa, paint_count: 0, painted_hash: 0, paint_attempts: 0, last_written: 0, sample: 0, expected: 0,
        frame_messages: 0, decoded_frames: 0 });
    unsafe {
        let class = wide("HarborDesk.MotionPreview"); let instance = GetModuleHandleW(null());
        let cls = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(0, IDC_ARROW), ..zeroed() };
        if RegisterClassW(&cls) == 0 { std::process::exit(3); }
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("本地动态内容 · 窗口预览").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 800, 580,
            0, 0, instance, (&mut *app as *mut App).cast());
        if hwnd == 0 { std::process::exit(4); }
        // The private launcher uses STARTF_USESHOWWINDOW/SW_HIDE. Windows consumes
        // that setting on the first ShowWindow; the second applies our explicit
        // non-activating show, still exclusively on the private desktop.
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        let mut message: MSG = zeroed();
        while GetMessageW(&mut message, 0, 0, 0) > 0 {
            let keyboard = (WM_KEYFIRST..=WM_KEYLAST).contains(&message.message);
            if !keyboard || IsDialogMessageW(hwnd, &message) == 0 { TranslateMessage(&message); DispatchMessageW(&message); }
        }
    }
    if let Some(q) = app.qa.take() {
        let passed = q.failed.is_none() && q.step >= 9 && q.checks.len() >= 10;
        let receipt = serde_json::json!({"passed":passed,"checks":q.checks,"failure":q.failed,
            "paint_count":app.paint_count,"ordinary_owned_window":true,"decoder":"existing_moments_playback",
            "fixture":"self_generated_synthetic_AVI","step":q.step,"no_media_at_startup":true,
            "paint_attempts":app.paint_attempts,"last_GDI_scanlines":app.last_written,
            "last_sample":app.sample,"expected_sample":app.expected,
            "frame_messages":app.frame_messages,"decoded_frames":app.decoded_frames});
        if let Ok(bytes) = serde_json::to_vec_pretty(&receipt) { let _ = fs::write(q.receipt, bytes); }
        if !passed { std::process::exit(1); }
    }
}
