//! Clipboard history (text / files / DIB image) and file stash drawer
//! with persistence under `%LOCALAPPDATA%\HarborDesk\island-tools.json`.

use crate::channel::wide;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    mem::size_of,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HGLOBAL, HWND, POINT},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
            OpenClipboard, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::{
        Shell::{DragQueryFileW, ShellExecuteW, DROPFILES, HDROP},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

pub(super) const CLIP_HISTORY_LIMIT: usize = 20;
pub(super) const STASH_FILES_LIMIT: usize = 24;
const MAX_DIB_BYTES: usize = 8 * 1024 * 1024;
const MAX_PERSIST_BYTES: u64 = 256 * 1024;

const CF_DIB_FMT: u32 = 8;
const CF_UNICODETEXT_FMT: u32 = 13;
const CF_HDROP_FMT: u32 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ClipPayload {
    Text(String),
    Files(Vec<String>),
    Image {
        dib: Vec<u8>,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Debug)]
pub(super) struct ClipRecord {
    pub id: u64,
    pub payload: ClipPayload,
    pub label: String,
    pub tag: &'static str,
}

impl ClipRecord {
    pub fn same_content(&self, other: &ClipPayload) -> bool {
        match (&self.payload, other) {
            (ClipPayload::Text(a), ClipPayload::Text(b)) => a == b,
            (ClipPayload::Files(a), ClipPayload::Files(b)) => a == b,
            (
                ClipPayload::Image {
                    dib: a,
                    width: aw,
                    height: ah,
                },
                ClipPayload::Image {
                    dib: b,
                    width: bw,
                    height: bh,
                },
            ) => aw == bw && ah == bh && a.len() == b.len() && a == b,
            _ => false,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct PersistedTools {
    clips: Vec<PersistedClip>,
    stash_files: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PersistedClip {
    Text { text: String },
    Files { paths: Vec<String> },
}

fn tools_store_path() -> Option<PathBuf> {
    let local = harbor_app_preferences::runtime::local_app_data_from_env()?;
    Some(local.join("HarborDesk").join("island-tools.json"))
}

pub(super) fn store_stash(files: &[String]) -> bool {
    tools_store_path().is_some_and(|path| write_stash(&path, files))
}

fn write_stash(path: &Path, files: &[String]) -> bool {
    update_tools(path, "stashFiles", serde_json::json!(&files[..files.len().min(STASH_FILES_LIMIT)]))
}

fn update_tools(path: &Path, key: &str, value: serde_json::Value) -> bool {
    static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = STORE.lock().unwrap_or_else(|error| error.into_inner());
    let mut data = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_PERSIST_BYTES => {
            let Some(value) = fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok()) else { return false };
            if !value.is_object() { return false; }
            value
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        _ => return false,
    };
    data[key] = value;
    let Ok(bytes) = serde_json::to_vec_pretty(&data) else { return false };
    if bytes.len() as u64 > MAX_PERSIST_BYTES || !path.parent().is_some_and(|parent| fs::create_dir_all(parent).is_ok()) { return false; }
    let tmp = path.with_extension(format!("{}.stash.tmp", std::process::id()));
    let Ok(mut file) = fs::File::create_new(&tmp) else { return false };
    let saved = std::io::Write::write_all(&mut file, &bytes).is_ok();
    drop(file);
    if saved && fs::rename(&tmp, path).is_ok() { return true; }
    let _ = fs::remove_file(tmp);
    false
}

pub(super) fn normalize_clip_preview(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in collapsed.chars().enumerate() {
        if idx >= 44 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

pub(super) fn file_display_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

pub(super) fn describe_payload(payload: &ClipPayload) -> (&'static str, String, String) {
    match payload {
        ClipPayload::Text(t) => {
            let preview = normalize_clip_preview(t);
            let toast = if preview.is_empty() {
                "已拷贝".to_string()
            } else {
                format!("已拷贝 · {preview}")
            };
            ("文本", preview, toast)
        }
        ClipPayload::Files(paths) => {
            let first = paths
                .first()
                .map(|p| file_display_name(p))
                .unwrap_or_else(|| "文件".into());
            let label = if paths.len() > 1 {
                format!("{first} 等 {} 个文件", paths.len())
            } else {
                first
            };
            let toast = format!("已拷贝 · {label}");
            ("文件", label, toast)
        }
        ClipPayload::Image { width, height, .. } => {
            let label = if *width > 0 && *height > 0 {
                format!("截图 / 图片 ({width}×{height})")
            } else {
                "剪贴板图片".to_string()
            };
            ("图片", label.clone(), format!("已拷贝 · {label}"))
        }
    }
}

pub(super) fn load_persisted_tools() -> (Vec<ClipRecord>, Vec<String>, u64) {
    let Some(path) = tools_store_path() else {
        return (Vec::new(), Vec::new(), 1);
    };
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return (Vec::new(), Vec::new(), 1);
    };
    if !meta.is_file() || meta.len() > MAX_PERSIST_BYTES {
        return (Vec::new(), Vec::new(), 1);
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return (Vec::new(), Vec::new(), 1);
    };
    let Ok(parsed) = serde_json::from_str::<PersistedTools>(&raw) else {
        return (Vec::new(), Vec::new(), 1);
    };
    let mut next_id = 1u64;
    let mut clips = Vec::new();
    for entry in parsed.clips.into_iter().take(CLIP_HISTORY_LIMIT) {
        let payload = match entry {
            PersistedClip::Text { text } if !text.trim().is_empty() => ClipPayload::Text(text),
            PersistedClip::Files { paths } if !paths.is_empty() => ClipPayload::Files(paths),
            _ => continue,
        };
        let (tag, label, _) = describe_payload(&payload);
        clips.push(ClipRecord {
            id: next_id,
            payload,
            label,
            tag,
        });
        next_id += 1;
    }
    let mut stash = Vec::new();
    for p in parsed.stash_files.into_iter().take(STASH_FILES_LIMIT) {
        if !p.trim().is_empty() && Path::new(&p).exists() {
            if !stash.iter().any(|e: &String| e.eq_ignore_ascii_case(&p)) {
                stash.push(p);
            }
        }
    }
    (clips, stash, next_id.max(1))
}

pub(super) fn save_clip_history(clips: &[ClipRecord]) {
    let Some(path) = tools_store_path() else {
        return;
    };
    let mut out_clips = Vec::new();
    for rec in clips.iter().take(CLIP_HISTORY_LIMIT) {
        match &rec.payload {
            ClipPayload::Text(t) => out_clips.push(PersistedClip::Text { text: t.clone() }),
            ClipPayload::Files(paths) => out_clips.push(PersistedClip::Files {
                paths: paths.clone(),
            }),
            ClipPayload::Image { .. } => {}
        }
    }
    update_tools(&path, "clips", serde_json::json!(out_clips));
}

pub(super) fn parse_dib_dimensions(dib: &[u8]) -> (u32, u32) {
    if dib.len() < 16 {
        return (0, 0);
    }
    let hdr_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
    if hdr_size >= 40 {
        let w = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]).unsigned_abs();
        let h = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]).unsigned_abs();
        (w.min(16384), h.min(16384))
    } else {
        (0, 0)
    }
}

pub(super) unsafe fn read_drop_paths(hdrop: HDROP) -> Vec<String> {
    if hdrop == 0 {
        return Vec::new();
    }
    let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
    let mut paths = Vec::new();
    for idx in 0..count.min(STASH_FILES_LIMIT as u32) {
        let len = DragQueryFileW(hdrop, idx, std::ptr::null_mut(), 0);
        if len > 0 && len < 4096 {
            let mut buf = vec![0u16; len as usize + 1];
            let got = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf.len() as u32);
            if got > 0 {
                paths.push(String::from_utf16_lossy(&buf[..got as usize]));
            }
        }
    }
    paths
}

pub(super) unsafe fn read_system_clipboard(hwnd: HWND) -> Option<ClipPayload> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let result = if IsClipboardFormatAvailable(CF_HDROP_FMT) != 0 {
        let h = GetClipboardData(CF_HDROP_FMT) as HDROP;
        let paths = read_drop_paths(h);
        if paths.is_empty() {
            None
        } else {
            Some(ClipPayload::Files(paths))
        }
    } else if IsClipboardFormatAvailable(CF_DIB_FMT) != 0 {
        let h = GetClipboardData(CF_DIB_FMT) as HGLOBAL;
        if !h.is_null() {
            let sz = GlobalSize(h);
            if sz >= 40 && sz <= MAX_DIB_BYTES {
                let ptr = GlobalLock(h) as *const u8;
                let dib = if !ptr.is_null() {
                    let slice = std::slice::from_raw_parts(ptr, sz);
                    let out = slice.to_vec();
                    GlobalUnlock(h);
                    out
                } else {
                    Vec::new()
                };
                if !dib.is_empty() {
                    let (width, height) = parse_dib_dimensions(&dib);
                    Some(ClipPayload::Image { dib, width, height })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT) != 0 {
        let h = GetClipboardData(CF_UNICODETEXT_FMT) as HGLOBAL;
        if !h.is_null() {
            let ptr = GlobalLock(h) as *const u16;
            let text = if !ptr.is_null() {
                let mut len = 0usize;
                while len < 65536 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                GlobalUnlock(h);
                s
            } else {
                String::new()
            };
            if text.trim().is_empty() {
                None
            } else {
                Some(ClipPayload::Text(text))
            }
        } else {
            None
        }
    } else {
        None
    };
    CloseClipboard();
    result
}

unsafe fn alloc_and_set_clipboard(format: u32, bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if mem.is_null() {
        return false;
    }
    let ptr = GlobalLock(mem) as *mut u8;
    if ptr.is_null() {
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    GlobalUnlock(mem);
    SetClipboardData(format, mem as HANDLE) != 0
}

pub(super) fn build_hdrop_bytes(paths: &[String]) -> Vec<u8> {
    let mut wide_chars: Vec<u16> = Vec::new();
    for p in paths {
        wide_chars.extend(p.encode_utf16());
        wide_chars.push(0);
    }
    wide_chars.push(0);
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    let mut out = Vec::with_capacity(size_of::<DROPFILES>() + wide_chars.len() * 2);
    let hdr_bytes = unsafe {
        std::slice::from_raw_parts((&header as *const DROPFILES).cast::<u8>(), size_of::<DROPFILES>())
    };
    out.extend_from_slice(hdr_bytes);
    for ch in wide_chars {
        out.extend_from_slice(&ch.to_le_bytes());
    }
    out
}

pub(super) unsafe fn write_payload_to_clipboard(hwnd: HWND, payload: &ClipPayload) -> bool {
    if OpenClipboard(hwnd) == 0 {
        return false;
    }
    let ok = if EmptyClipboard() != 0 {
        match payload {
            ClipPayload::Text(text) => {
                let wide_units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(
                    wide_units.as_ptr().cast::<u8>(),
                    wide_units.len() * size_of::<u16>(),
                );
                alloc_and_set_clipboard(CF_UNICODETEXT_FMT, bytes)
            }
            ClipPayload::Files(paths) => {
                let valid: Vec<String> = paths
                    .iter()
                    .filter(|p| Path::new(p).exists())
                    .cloned()
                    .collect();
                if valid.is_empty() {
                    false
                } else {
                    let bytes = build_hdrop_bytes(&valid);
                    alloc_and_set_clipboard(CF_HDROP_FMT, &bytes)
                }
            }
            ClipPayload::Image { dib, .. } => alloc_and_set_clipboard(CF_DIB_FMT, dib),
        }
    } else {
        false
    };
    CloseClipboard();
    ok
}

pub(super) unsafe fn open_stashed_file(path: &str) {
    if !Path::new(path).exists() {
        return;
    }
    let target = wide(path);
    ShellExecuteW(0, null(), target.as_ptr(), null(), null(), SW_SHOWNORMAL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_stash_preserves_documents_and_clipboard_entries() {
        let folder = std::env::temp_dir().join(format!("HarborStashStore-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let original = folder.join("海港 文件.txt");
        let store = folder.join("store.json");
        fs::write(&original, "test").unwrap();
        let saved = serde_json::json!({"clips":[{"kind":"text","text":"sample"}], "future":true});
        fs::write(&store, saved.to_string()).unwrap();
        assert!(write_stash(&store, &[original.to_string_lossy().into_owned()]));
        assert!(write_stash(&store, &[]));
        let result: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
        assert_eq!(result["clips"],saved["clips"]);
        assert_eq!(result["future"],true);
        assert_eq!(result["stashFiles"],serde_json::json!([]));
        assert_eq!(fs::read_to_string(&original).unwrap(),"test");
        fs::remove_file(store).unwrap();
        fs::remove_file(original).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn hdrop_buffer_encodes_double_null_utf16_paths() {
        let bytes = build_hdrop_bytes(&[r"C:\a.txt".into(), r"D:\b.png".into()]);
        assert!(bytes.len() > size_of::<DROPFILES>() + 16);
        let p_files = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        assert_eq!(p_files as usize, size_of::<DROPFILES>());
        let tail = &bytes[bytes.len() - 4..];
        assert_eq!(tail, &[0, 0, 0, 0]);
    }

    #[test]
    fn dib_dimensions_parse_safely_and_handle_top_down_height() {
        let mut hdr = vec![0u8; 40];
        hdr[0..4].copy_from_slice(&40u32.to_le_bytes());
        hdr[4..8].copy_from_slice(&1920i32.to_le_bytes());
        hdr[8..12].copy_from_slice(&(-1080i32).to_le_bytes());
        assert_eq!(parse_dib_dimensions(&hdr), (1920, 1080));
        assert_eq!(parse_dib_dimensions(&[1, 2, 3]), (0, 0));
    }
}
