//! Ordered, persistent dock pins for the v2 layout file.
//!
//! `dock-layout-v2.json` is independent from the legacy three-slot
//! `dock-pins.json`. The old file is only read when the v2 file is absent, and
//! it is never rewritten.

use crate::json::{self, Json};
use crate::win::{validate_args_for_browser, validate_stored_pin_for_slot};
use crate::Pin;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

/// Upper bound for persisted ordered entries.
pub const MAX_PINS: usize = 32;

const CONFIG_FILE: &str = "dock-layout-v2.json";
const VERSION: usize = 2;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One ordered dock entry. `pin = None` means "auto-detect the visible
/// default for this browser"; a cancelled pin simply has no row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub browser: usize,
    pub pin: Option<crate::Pin>,
    pub app_id: Option<String>,
}

impl Entry {
    /// One menu identity: browser slot, executable path (ASCII
    /// case-insensitive), exact argv, and exact AppID. Two profiles of the
    /// same executable are distinct; two different non-empty AppIDs may
    /// coexist even when exe and argv are identical.
    pub fn same_identity(&self, other: &Self) -> bool {
        if self.browser != other.browser || self.app_id != other.app_id {
            return false;
        }
        match (&self.pin, &other.pin) {
            (None, None) => true,
            (Some(left), Some(right)) => {
                ascii_eq_ignore_case(&left.path, &right.path) && left.args == right.args
            }
            _ => false,
        }
    }
}

fn ascii_eq_ignore_case(left: &Path, right: &Path) -> bool {
    left.as_os_str().eq_ignore_ascii_case(right.as_os_str())
}

/// Load the ordered layout from `dir`.
///
/// A missing v2 file falls back to `crate::load(dir)` and maps its fixed slots
/// into rows. Any existing but invalid v2 file is an error and never falls
/// back, so a bad new file cannot silently replace a good old configuration.
pub fn load(dir: &Path) -> Result<Vec<Entry>, String> {
    validate_dir(dir)?;

    match fs::metadata(dir) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!("配置目录路径不是目录：{}", dir.display()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(default_entries());
        }
        Err(error) => {
            return Err(format!("无法访问配置目录 {}：{}", dir.display(), error));
        }
    }

    let path = dir.join(CONFIG_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return legacy_entries(dir),
        Err(error) => {
            return Err(format!("无法读取配置 {}：{}", path.display(), error));
        }
    };
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "配置文件不能是符号链接或重解析点：{}",
            path.display()
        ));
    }
    if !metadata.is_file() {
        return Err(format!("配置路径不是文件：{}", path.display()));
    }
    if metadata.len() > MAX_CONFIG_BYTES {
        return Err(format!(
            "配置文件过大（上限 {} 字节）：{}",
            MAX_CONFIG_BYTES,
            path.display()
        ));
    }

    let file =
        File::open(&path).map_err(|error| format!("无法读取配置 {}：{}", path.display(), error))?;
    let mut reader = file.take(MAX_CONFIG_BYTES + 1);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| format!("无法读取配置 {}：{}", path.display(), error))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(format!(
            "配置文件过大（上限 {} 字节）：{}",
            MAX_CONFIG_BYTES,
            path.display()
        ));
    }

    let mut text = String::from_utf8(bytes)
        .map_err(|_| "配置 JSON 损坏：文件不是有效的 UTF-8。".to_string())?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    parse_layout(&text)
}

/// Validate every row, then atomically replace `dock-layout-v2.json`.
///
/// An existing v2 file is not touched when validation or serialization fails.
/// The temporary file is created in the same directory and replaces the final
/// name with `MoveFileExW(..., REPLACE_EXISTING | WRITE_THROUGH)`.
pub fn save(dir: &Path, rows: &[Entry]) -> Result<(), String> {
    validate_dir(dir)?;
    if rows.len() > MAX_PINS {
        return Err(format!(
            "固定项数量超过上限 {}（实际 {}）。",
            MAX_PINS,
            rows.len()
        ));
    }

    let normalized = validate_rows(rows)?;
    let text = serialize(&normalized)?;
    if text.len() as u64 > MAX_CONFIG_BYTES {
        return Err(format!("配置内容过大（上限 {} 字节）。", MAX_CONFIG_BYTES));
    }

    fs::create_dir_all(dir)
        .map_err(|error| format!("无法创建配置目录 {}：{}", dir.display(), error))?;
    let canonical_dir = fs::canonicalize(dir)
        .map_err(|error| format!("无法解析配置目录 {}：{}", dir.display(), error))?;
    let config_path = canonical_dir.join(CONFIG_FILE);
    match fs::symlink_metadata(&config_path) {
        Ok(metadata) if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            return Err(format!(
                "配置文件不能是符号链接或重解析点：{}",
                config_path.display()
            ));
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(format!("配置路径不是文件：{}", config_path.display()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "无法检查配置文件 {}：{}",
                config_path.display(),
                error
            ));
        }
    }

    let (temp_path, mut file) = create_temp(&canonical_dir)?;
    let write_result = file
        .write_all(text.as_bytes())
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "无法写入临时配置文件 {}：{}",
            temp_path.display(),
            error
        ));
    }

    let temp_wide = match to_wide_nul(&temp_path) {
        Ok(wide) => wide,
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    let config_wide = match to_wide_nul(&config_path) {
        Ok(wide) => wide,
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    let ok = unsafe {
        MoveFileExW(
            temp_wide.as_ptr(),
            config_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "无法替换配置文件 {}：{}",
            config_path.display(),
            error
        ));
    }
    Ok(())
}

fn validate_dir(dir: &Path) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err("配置目录不能为空。".to_string());
    }
    if dir.as_os_str().encode_wide().any(|ch| ch == 0) {
        return Err("配置目录包含 NUL 字符。".to_string());
    }
    Ok(())
}

fn default_entries() -> Vec<Entry> {
    (0..3)
        .map(|browser| Entry {
            browser,
            pin: None,
            app_id: None,
        })
        .collect()
}

fn legacy_entries(dir: &Path) -> Result<Vec<Entry>, String> {
    let slots = crate::load(dir)?;
    Ok(slots
        .into_iter()
        .enumerate()
        .map(|(browser, pin)| Entry {
            browser,
            pin,
            app_id: None,
        })
        .collect())
}

fn validate_rows(rows: &[Entry]) -> Result<Vec<Entry>, String> {
    let mut normalized = Vec::with_capacity(rows.len());
    let mut autos = [false; 3];
    for (index, row) in rows.iter().enumerate() {
        let context = format!("新版固定项第 {} 项", index + 1);
        if row.browser >= 3 {
            return Err(format!(
                "{context}的浏览器槽位越界：{}（只允许 0、1、2）。",
                row.browser
            ));
        }
        if let Some(app_id) = &row.app_id {
            validate_app_id(app_id, &context)?;
        }
        if row.pin.is_none() {
            if row.app_id.is_some() {
                return Err(format!("{context}是自动探测项，app_id 必须为 null。"));
            }
            if autos[row.browser] {
                return Err(format!(
                    "{context}重复：浏览器槽位 {} 只能有一个自动探测项。",
                    row.browser
                ));
            }
            autos[row.browser] = true;
        }

        let pin = match &row.pin {
            None => None,
            Some(pin) => {
                let (browser, path) = validate_stored_pin_for_slot(&pin.path, row.browser)
                    .map_err(|error| format!("{context}：{error}"))?;
                validate_args_for_browser(browser, &pin.args, &context)?;
                Some(Pin {
                    path,
                    args: pin.args.clone(),
                })
            }
        };
        let entry = Entry {
            browser: row.browser,
            pin,
            app_id: row.app_id.clone(),
        };
        if normalized
            .iter()
            .any(|existing: &Entry| existing.same_identity(&entry))
        {
            return Err(format!("{context}与前面的固定项重复。"));
        }
        normalized.push(entry);
    }
    Ok(normalized)
}

fn validate_app_id(app_id: &str, context: &str) -> Result<(), String> {
    if app_id.is_empty() {
        return Err(format!("{context}的 app_id 不能为空字符串。"));
    }
    if app_id.chars().any(char::is_control) {
        return Err(format!("{context}的 app_id 包含控制字符。"));
    }
    // AUMIDs are bounded; count UTF-16 code units, not Rust chars.
    if app_id.encode_utf16().count() > 128 {
        return Err(format!("{context}的 app_id 超过 128 个 UTF-16 单元。"));
    }
    Ok(())
}

fn create_temp(dir: &Path) -> Result<(PathBuf, File), String> {
    for _ in 0..128 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(".{}.{}.{}.tmp", CONFIG_FILE, std::process::id(), counter);
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "无法创建临时配置文件 {}：{}",
                    path.display(),
                    error
                ));
            }
        }
    }
    Err("无法创建唯一的临时配置文件。".to_string())
}

fn to_wide_nul(path: &Path) -> Result<Vec<u16>, String> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("路径包含 NUL 字符。".to_string());
    }
    wide.push(0);
    Ok(wide)
}

fn serialize(rows: &[Entry]) -> Result<String, String> {
    let mut output = String::new();
    output.push_str("{\n  \"version\": 2,\n  \"entries\": ");
    if rows.is_empty() {
        output.push_str("[]\n}\n");
        return Ok(output);
    }
    output.push_str("[\n");
    for (index, row) in rows.iter().enumerate() {
        output.push_str("    {\n      \"browser\": ");
        output.push_str(&row.browser.to_string());
        output.push_str(",\n      \"pin\": ");
        match &row.pin {
            None => output.push_str("null"),
            Some(pin) => {
                let path = pin.path.to_str().ok_or_else(|| {
                    format!(
                        "新版固定项第 {} 项的路径无法表示为 UTF-8，不能写入 JSON。",
                        index + 1
                    )
                })?;
                output.push_str("{\n        \"path\": ");
                json::push_string(&mut output, path);
                output.push_str(",\n        \"args\": ");
                push_args(&mut output, &pin.args);
                output.push_str("\n      }");
            }
        }
        output.push_str(",\n      \"app_id\": ");
        match &row.app_id {
            None => output.push_str("null"),
            Some(app_id) => json::push_string(&mut output, app_id),
        }
        output.push_str("\n    }");
        if index + 1 < rows.len() {
            output.push(',');
        }
        output.push('\n');
    }
    output.push_str("  ]\n}\n");
    Ok(output)
}

fn push_args(output: &mut String, args: &[String]) {
    if args.is_empty() {
        output.push_str("[]");
        return;
    }
    output.push_str("[\n");
    for (index, arg) in args.iter().enumerate() {
        output.push_str("          ");
        json::push_string(output, arg);
        if index + 1 < args.len() {
            output.push(',');
        }
        output.push('\n');
    }
    output.push_str("        ]");
}

fn parse_layout(text: &str) -> Result<Vec<Entry>, String> {
    let root = json::parse(text)?;
    let Json::Object(fields) = root else {
        return Err("配置 JSON 顶层必须是对象。".to_string());
    };
    json::reject_unknown(&fields, &["version", "entries"], "配置 JSON")?;

    let version = json::field(&fields, "version", "配置 JSON")?;
    match version {
        Json::Number(raw) if raw == "2" => {}
        Json::Number(raw) => {
            return Err(format!("配置版本不受支持：{raw}（当前支持 {VERSION}）。"));
        }
        _ => return Err("配置版本字段必须是整数。".to_string()),
    }

    let entries = json::field(&fields, "entries", "配置 JSON")?;
    let Json::Array(items) = entries else {
        return Err("配置 entries 字段必须是数组。".to_string());
    };
    if items.len() > MAX_PINS {
        return Err(format!(
            "固定项数量超过上限 {}（实际 {}）。",
            MAX_PINS,
            items.len()
        ));
    }

    let mut rows = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        rows.push(parse_entry(item, index)?);
    }
    validate_rows(&rows)
}

fn parse_entry(value: &Json, index: usize) -> Result<Entry, String> {
    let context = format!("新版固定项第 {} 项", index + 1);
    let Json::Object(fields) = value else {
        return Err(format!("{context}必须是对象。"));
    };
    json::reject_unknown(fields, &["browser", "pin", "app_id"], &context)?;

    let browser = parse_browser(json::field(fields, "browser", &context)?, &context)?;
    let pin = match json::optional_field(fields, "pin") {
        None | Some(Json::Null) => None,
        Some(Json::Object(pin_fields)) => Some(parse_pin(pin_fields, &context)?),
        Some(_) => return Err(format!("{context}的 pin 必须是 null 或对象。")),
    };
    let app_id = match json::optional_field(fields, "app_id") {
        None | Some(Json::Null) => None,
        Some(Json::String(text)) => {
            if text.chars().any(char::is_control) {
                return Err(format!("{context}的 app_id 包含控制字符。"));
            }
            Some(text.clone())
        }
        Some(_) => return Err(format!("{context}的 app_id 必须是 null 或字符串。")),
    };
    Ok(Entry {
        browser,
        pin,
        app_id,
    })
}

fn parse_browser(value: &Json, context: &str) -> Result<usize, String> {
    let Json::Number(raw) = value else {
        return Err(format!("{context}的 browser 必须是整数。"));
    };
    if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("{context}的 browser 必须是非负整数。"));
    }
    let browser: usize = raw
        .parse()
        .map_err(|_| format!("{context}的 browser 超出范围。"))?;
    if browser >= 3 {
        return Err(format!(
            "{context}的浏览器槽位越界：{browser}（只允许 0、1、2）。"
        ));
    }
    Ok(browser)
}

fn parse_pin(fields: &[(String, Json)], context: &str) -> Result<Pin, String> {
    json::reject_unknown(fields, &["path", "args"], context)?;
    let path_text = json::as_string(
        json::field(fields, "path", context)?,
        &format!("{context}的 path"),
    )?;
    let args_value = json::field(fields, "args", context)?;
    let Json::Array(items) = args_value else {
        return Err(format!("{context}的 args 必须是字符串数组。"));
    };
    let mut args = Vec::with_capacity(items.len());
    for item in items {
        args.push(json::as_string(item, &format!("{context}的 args 元素"))?.to_string());
    }
    Ok(Pin {
        path: PathBuf::from(path_text),
        args,
    })
}
