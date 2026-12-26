use super::{post_json, wide, WindowState, WM_MOMENT_FRAME};
use harbor_moments_library::MediaKind as LibraryKind;
use harbor_moments_playback::{source_crop, Controller, MediaFrame, MediaKind, Update};
use serde_json::json;
use std::{cell::RefCell, path::Path, time::{Duration, Instant}};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Environment12, ICoreWebView2_17, ICoreWebView2_2,
    COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
};
use windows::{core::{Interface, PCWSTR}, Win32::{Foundation::{HWND, LPARAM, WPARAM}, UI::WindowsAndMessaging::PostMessageW}};

pub(super) struct Player {
    controller: Controller,
    ticket: u64,
    generation: u64,
    size: [u32; 2],
    last_frame: Option<Instant>,
}

impl Player {
    fn new(hwnd: HWND) -> Result<Self, String> {
        let handle = hwnd.0 as isize;
        let controller = Controller::new(move || unsafe {
            let _ = PostMessageW(Some(HWND(handle as *mut _)), WM_MOMENT_FRAME, WPARAM(0), LPARAM(0));
        }).map_err(|error| format!("相册解码器启动失败：{error}"))?;
        Ok(Self { controller, ticket: 0, generation: 0, size: [320, 210], last_frame: None })
    }

    pub(super) fn pause(&self, ticket: u64, paused: bool) {
        if ticket == self.ticket { self.controller.set_paused(paused); }
    }

    fn select(&mut self, index: Option<usize>, ticket: u64, size: [u32; 2]) -> Result<(), String> {
        self.ticket = ticket;
        self.generation = self.controller.clear();
        self.last_frame = None;
        let Some(index) = index else { return Ok(()) };
        let saved = crate::widget_store::load();
        let path = Path::new(saved.moment_photos.get(index).ok_or("相册已更改，请重新加载")?);
        if !path.is_absolute() || !path.is_file() { return Err("文件已移走或无法读取".into()); }
        let kind = match LibraryKind::from_path(path) {
            Some(LibraryKind::Photo) => MediaKind::Photo,
            Some(LibraryKind::Video) => MediaKind::Video,
            None => return Err("暂不支持此格式".into()),
        };
        self.size = size;
        self.generation = self.controller.select(path.to_owned(), kind, false);
        Ok(())
    }
}

fn report(webview: &ICoreWebView2, ticket: u64, message: &str) {
    post_json(webview, &json!({"type":"momentError","ticket":ticket,"error":message}));
}

pub(super) fn select(state: &RefCell<WindowState>, index: Option<usize>, ticket: u64, size: [u32; 2]) {
    let Ok(mut window) = state.try_borrow_mut() else { return };
    let result = (|| {
        if window.moments.is_none() && index.is_some() {
            window.moments = Some(Player::new(window.hwnd)?);
        }
        if let Some(player) = &mut window.moments { player.select(index, ticket, size)?; }
        Ok::<(), String>(())
    })();
    let view = window.webview.clone();
    drop(window);
    if let (Err(message), Some(webview)) = (result, view) { report(&webview, ticket, &message); }
}

pub(super) fn present(state: &RefCell<WindowState>) {
    let Ok(mut window) = state.try_borrow_mut() else { return };
    let Some(webview) = window.webview.clone() else { return };
    let Some(player) = &mut window.moments else { return };
    let ticket = player.ticket;
    let size = player.size;
    match player.controller.take_latest() {
        Some(Update::Frame { generation, frame, completed_loops, .. }) if generation == player.generation => {
            if player.last_frame.is_some_and(|last| last.elapsed() < Duration::from_millis(30)) { return; }
            player.last_frame = Some(Instant::now());
            drop(window);
            if let Err(error) = send_frame(&webview, ticket, &frame, size, completed_loops) {
                if let Ok(window) = state.try_borrow() {
                    if let Some(player) = &window.moments { player.pause(ticket, true); }
                }
                report(&webview, ticket, &format!("传送画面失败，请检查 WebView2：{error}"));
            }
        }
        Some(Update::Failed { generation, message }) if generation == player.generation => {
            drop(window);
            report(&webview, ticket, &format!("无法解码：{message}"));
        }
        _ => {}
    }
}

fn send_frame(webview: &ICoreWebView2, ticket: u64, frame: &MediaFrame, [width, height]: [u32; 2], loops: u64) -> windows::core::Result<()> {
    let Some([left, top, crop_width, crop_height]) = source_crop([frame.width(), frame.height()], [width, height]) else { return Ok(()) };
    let meta = wide(&json!({"ticket":ticket,"width":width,"height":height,"loops":loops}).to_string());
    unsafe {
        let environment = webview.cast::<ICoreWebView2_2>()?.Environment()?.cast::<ICoreWebView2Environment12>()?;
        let length = width as usize * height as usize * 4;
        let buffer = environment.CreateSharedBuffer(length as u64)?;
        let mut pixels = std::ptr::null_mut();
        buffer.Buffer(&mut pixels)?;
        if pixels.is_null() { return Err(windows::Win32::Foundation::E_POINTER.into()); }
        let rgba = std::slice::from_raw_parts_mut(pixels, length);
        let source = frame.pixels_bgra();
        for (row, scanline) in rgba.chunks_exact_mut(width as usize * 4).enumerate() {
            let origin = (top + row as u32 * crop_height / height) as usize * frame.stride();
            for (column, pixel) in scanline.chunks_exact_mut(4).enumerate() {
                let offset = origin + (left + column as u32 * crop_width / width) as usize * 4;
                pixel.copy_from_slice(&[source[offset + 2], source[offset + 1], source[offset], source[offset + 3]]);
            }
        }
        let result = webview.cast::<ICoreWebView2_17>()?.PostSharedBufferToScript(&buffer, COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, PCWSTR(meta.as_ptr()));
        let _ = buffer.Close();
        result
    }
}
