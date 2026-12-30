//! Lightweight, cross-process append-only runtime & crash event log
//! (`%LOCALAPPDATA%\HarborDesk\logs\runtime.log`).
//!
//! Designed so every HarborDock process (main Dock, Studio, Activity Island,
//! glass widgets, wallpaper engine, quick center) can record structured
//! component warnings, errors, and panics safely without third-party crates.

use crate::runtime::local_app_data_from_env;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub const LOG_DIR_NAME: &str = "logs";
pub const LOG_FILE_NAME: &str = "runtime.log";
pub const LOG_ROTATE_NAME: &str = "runtime.1.log";
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE_CHARS: usize = 1024;
static WRITE_LOCK: Mutex<()> = Mutex::new(());
static COMPONENT_ROLE: OnceLock<String> = OnceLock::new();
static SESSION_START: OnceLock<String> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub timestamp: String,
    pub pid: u32,
    pub level: String,
    pub component: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentLogSummary {
    pub warn_count: usize,
    pub error_count: usize,
    pub panic_count: usize,
    pub last_timestamp: String,
    pub last_level: String,
    pub last_message: String,
}

pub fn log_file_path_in(local_app_data: &Path) -> PathBuf {
    local_app_data
        .join("HarborDesk")
        .join(LOG_DIR_NAME)
        .join(LOG_FILE_NAME)
}

pub fn log_file_path() -> Option<PathBuf> {
    local_app_data_from_env().map(|root| log_file_path_in(&root))
}

pub fn redact_sensitive_paths(input: &str) -> String {
    let mut text = input.to_string();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            text = text.replace(trimmed, "%USERPROFILE%");
            let slash = trimmed.replace('\\', "/");
            if slash != trimmed {
                text = text.replace(&slash, "%USERPROFILE%");
            }
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        let trimmed = user.trim();
        if trimmed.len() >= 2 {
            text = text.replace(&format!("\\Users\\{trimmed}\\"), "\\Users\\%USER%\\");
            text = text.replace(&format!("/Users/{trimmed}/"), "/Users/%USER%/");
        }
    }
    text
}

fn sanitize_field(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_paths(raw);
    let mut cleaned = String::with_capacity(redacted.len().min(max_chars));
    let mut prev_ws = false;
    for ch in redacted.chars() {
        let mapped = match ch {
            '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => ' ',
            c => c,
        };
        if mapped == ' ' {
            if !prev_ws && !cleaned.is_empty() {
                cleaned.push(' ');
            }
            prev_ws = true;
        } else {
            cleaned.push(mapped);
            prev_ws = false;
        }
        if cleaned.chars().count() >= max_chars {
            break;
        }
    }
    cleaned.trim().to_string()
}

fn current_timestamp() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
        )
    }
    #[cfg(not(windows))]
    {
        "1970-01-01 00:00:00.000".to_string()
    }
}

fn current_pid() -> u32 {
    std::process::id()
}

fn format_line(level: &str, component: &str, message: &str) -> String {
    let ts = current_timestamp();
    let pid = current_pid();
    let lvl = sanitize_field(level, 12).to_ascii_uppercase();
    let comp = sanitize_field(component, 40);
    let comp = if comp.is_empty() {
        "core".to_string()
    } else {
        comp
    };
    let msg = sanitize_field(message, MAX_LINE_CHARS);
    format!("{ts} [PID:{pid}] [{lvl}] [{comp}] {msg}\n")
}

pub fn append_line_to(path: &Path, line: &str) {
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = fs::create_dir_all(parent);
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_file() && meta.len() + line.len() as u64 > MAX_LOG_BYTES {
            let rotated = parent.join(LOG_ROTATE_NAME);
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(path, &rotated);
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_APPEND_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .access_mode(FILE_APPEND_DATA)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(path)
        {
            let _ = file.write_all(line.as_bytes());
            return;
        }
    }

    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn record(component: &str, level: &str, message: impl AsRef<str>) {
    let Some(path) = log_file_path() else {
        return;
    };
    let line = format_line(level, component, message.as_ref());
    if let Ok(_guard) = WRITE_LOCK.try_lock() {
        append_line_to(&path, &line);
    } else {
        append_line_to(&path, &line);
    }
}

pub fn info(component: &str, message: impl AsRef<str>) {
    record(component, "INFO", message);
}

pub fn warn(component: &str, message: impl AsRef<str>) {
    record(component, "WARN", message);
}

pub fn error(component: &str, message: impl AsRef<str>) {
    record(component, "ERROR", message);
}

/// Installs a global panic hook once per process that records crashes into the
/// shared cross-process runtime log before chaining to the previous hook.
pub fn install_panic_hook(component: &str) {
    SESSION_START.get_or_init(current_timestamp);
    let role = sanitize_field(component, 40);
    let role = if role.is_empty() {
        "dock".to_string()
    } else {
        role
    };
    if COMPONENT_ROLE.set(role).is_err() {
        return;
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let comp = COMPONENT_ROLE.get().map(String::as_str).unwrap_or("core");
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        record(comp, "PANIC", format!("panic at {loc}: {payload}"));
        prev(info);
    }));
}

pub fn parse_line(line: &str) -> Option<LogEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let pid_start = trimmed.find(" [PID:")?;
    let timestamp = trimmed[..pid_start].trim().to_string();
    let rest = &trimmed[pid_start + 6..];
    let pid_end = rest.find(']')?;
    let pid = rest[..pid_end].trim().parse::<u32>().ok()?;
    let rest = rest[pid_end + 1..].trim_start();
    let rest = rest.strip_prefix('[')?;
    let lvl_end = rest.find(']')?;
    let level = rest[..lvl_end].trim().to_string();
    let rest = rest[lvl_end + 1..].trim_start();
    let rest = rest.strip_prefix('[')?;
    let comp_end = rest.find(']')?;
    let component = rest[..comp_end].trim().to_string();
    let message = rest[comp_end + 1..].trim().to_string();
    Some(LogEntry {
        timestamp,
        pid,
        level,
        component,
        message,
    })
}

pub fn read_recent_entries_from(path: &Path, max_lines: usize) -> Vec<LogEntry> {
    if max_lines == 0 {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<LogEntry> = raw.lines().filter_map(parse_line).collect();
    if entries.len() > max_lines {
        entries.drain(0..(entries.len() - max_lines));
    }
    entries
}

pub fn read_recent_entries(max_lines: usize) -> Vec<LogEntry> {
    let Some(path) = log_file_path() else {
        return Vec::new();
    };
    read_recent_entries_from(&path, max_lines)
}

pub fn from_current_session(entry: &LogEntry) -> bool {
    entry.pid == current_pid() && SESSION_START.get().is_none_or(|start| &entry.timestamp >= start)
}

pub fn summarize_by_component(entries: &[LogEntry]) -> BTreeMap<String, ComponentLogSummary> {
    let mut map: BTreeMap<String, ComponentLogSummary> = BTreeMap::new();
    for entry in entries {
        let lvl = entry.level.as_str();
        if !matches!(lvl, "WARN" | "ERROR" | "PANIC") {
            continue;
        }
        let item = map.entry(entry.component.clone()).or_default();
        match lvl {
            "WARN" => item.warn_count += 1,
            "ERROR" => item.error_count += 1,
            "PANIC" => item.panic_count += 1,
            _ => {}
        }
        item.last_timestamp = entry.timestamp.clone();
        item.last_level = entry.level.clone();
        item.last_message = entry.message.clone();
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_parses_and_summarizes_component_entries() {
        let dir = std::env::temp_dir().join(format!(
            "harbor-runtime-log-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = log_file_path_in(&dir);

        append_line_to(&path, &format_line("INFO", "dock", "started"));
        append_line_to(&path, &format_line("WARN", "wallpaper-live", "mpv fallback to webview2"));
        append_line_to(&path, &format_line("ERROR", "brightness", "WMI access denied\nline2"));
        append_line_to(&path, &format_line("PANIC", "activity-island", "panic at win32.rs:10"));

        let entries = read_recent_entries_from(&path, 10);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[2].component, "brightness");
        assert!(!entries[2].message.contains('\n'));

        let summary = summarize_by_component(&entries);
        assert!(!summary.contains_key("dock"));
        assert_eq!(summary["wallpaper-live"].warn_count, 1);
        assert_eq!(summary["brightness"].error_count, 1);
        assert_eq!(summary["activity-island"].panic_count, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
