use crate::json::{self, Json};
use crate::win::{validate_args_for_browser, validate_pin_for_slot};
use crate::Pin;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

const CONFIG_FILE: &str = "dock-pins.json";
const VERSION: u64 = 1;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn load(dir: &Path) -> Result<[Option<Pin>; 3], String> {
    if dir.as_os_str().is_empty() {
        return Err("配置目录不能为空。".to_string());
    }
    if has_nul(dir) {
        return Err("配置目录包含 NUL 字符。".to_string());
    }

    match fs::metadata(dir) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!("配置目录路径不是目录：{}", dir.display()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok([None, None, None]);
        }
        Err(error) => {
            return Err(format!("无法访问配置目录 {}：{}", dir.display(), error));
        }
    }

    let path = dir.join(CONFIG_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok([None, None, None]);
        }
        Err(error) => {
            return Err(format!("无法读取配置 {}：{}", path.display(), error));
        }
    };
    if metadata.file_attributes() & 0x400 != 0 {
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
    parse_config(&text)
}

pub(crate) fn save(dir: &Path, slots: &[Option<Pin>; 3]) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err("配置目录不能为空。".to_string());
    }
    if has_nul(dir) {
        return Err("配置目录包含 NUL 字符。".to_string());
    }

    let mut normalized: [Option<Pin>; 3] = [None, None, None];
    for (slot, entry) in slots.iter().enumerate() {
        if let Some(pin) = entry {
            let (browser, path) = validate_pin_for_slot(&pin.path, slot)?;
            validate_args_for_browser(browser, &pin.args, &format!("配置槽位 {}", slot + 1))?;
            normalized[slot] = Some(Pin {
                path,
                args: pin.args.clone(),
            });
        }
    }

    let text = serialize(&normalized)?;
    fs::create_dir_all(dir)
        .map_err(|error| format!("无法创建配置目录 {}：{}", dir.display(), error))?;
    let canonical_dir = fs::canonicalize(dir)
        .map_err(|error| format!("无法解析配置目录 {}：{}", dir.display(), error))?;
    let config_path = canonical_dir.join(CONFIG_FILE);
    match fs::symlink_metadata(&config_path) {
        Ok(metadata) if metadata.file_attributes() & 0x400 != 0 => {
            return Err(format!(
                "配置文件不能是符号链接或重解析点：{}",
                config_path.display()
            ));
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

fn has_nul(path: &Path) -> bool {
    path.as_os_str().encode_wide().any(|ch| ch == 0)
}

fn to_wide_nul(path: &Path) -> Result<Vec<u16>, String> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("路径包含 NUL 字符。".to_string());
    }
    wide.push(0);
    Ok(wide)
}

fn create_temp(dir: &Path) -> Result<(PathBuf, File), String> {
    for _ in 0..128 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!(".dock-pins.json.{}.{}.tmp", std::process::id(), counter);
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

fn serialize(slots: &[Option<Pin>; 3]) -> Result<String, String> {
    let mut output = String::new();
    output.push_str("{\n  \"version\": 1,\n  \"pins\": [\n");
    for (slot, entry) in slots.iter().enumerate() {
        output.push_str("    ");
        match entry {
            None => output.push_str("null"),
            Some(pin) => {
                let path = pin.path.to_str().ok_or_else(|| {
                    format!(
                        "配置槽位 {} 的路径无法表示为 UTF-8，不能写入 JSON。",
                        slot + 1
                    )
                })?;
                output.push_str("{\n      \"path\": ");
                json::push_string(&mut output, path);
                output.push_str(",\n      \"args\": ");
                write_args(&mut output, &pin.args);
                output.push_str("\n    }");
            }
        }
        if slot + 1 < slots.len() {
            output.push(',');
        }
        output.push('\n');
    }
    output.push_str("  ]\n}\n");
    Ok(output)
}

fn write_args(output: &mut String, args: &[String]) {
    if args.is_empty() {
        output.push_str("[]");
        return;
    }
    output.push_str("[\n");
    for (index, arg) in args.iter().enumerate() {
        output.push_str("        ");
        json::push_string(output, arg);
        if index + 1 < args.len() {
            output.push(',');
        }
        output.push('\n');
    }
    output.push_str("      ]");
}

fn parse_config(text: &str) -> Result<[Option<Pin>; 3], String> {
    let root = json::parse(text)?;
    let Json::Object(fields) = root else {
        return Err("配置 JSON 顶层必须是对象。".to_string());
    };
    json::reject_unknown(&fields, &["version", "pins"], "配置 JSON")?;

    let version_value = fields
        .iter()
        .find(|entry| entry.0 == "version")
        .map(|entry| &entry.1)
        .ok_or_else(|| "配置版本字段缺失。".to_string())?;
    let version_raw = match version_value {
        Json::Number(raw) => raw,
        _ => return Err("配置版本字段必须是整数。".to_string()),
    };
    if version_raw.as_str() != "1" {
        return Err(format!(
            "配置版本不受支持：{version_raw}（当前支持 {VERSION}）。"
        ));
    }

    let pins_value = fields
        .iter()
        .find(|entry| entry.0 == "pins")
        .map(|entry| &entry.1)
        .ok_or_else(|| "配置 pins 字段缺失。".to_string())?;
    let Json::Array(items) = pins_value else {
        return Err("配置 pins 字段必须是数组。".to_string());
    };
    if items.len() != 3 {
        return Err(format!(
            "配置 pins 必须恰好包含 3 个槽位，实际 {} 个。",
            items.len()
        ));
    }

    let mut slots: [Option<Pin>; 3] = [None, None, None];
    for (slot, item) in items.iter().enumerate() {
        slots[slot] = parse_pin(item, slot)?;
    }
    Ok(slots)
}

fn parse_pin(value: &Json, slot: usize) -> Result<Option<Pin>, String> {
    match value {
        Json::Null => Ok(None),
        Json::Object(fields) => {
            let context = format!("配置槽位 {}", slot + 1);
            json::reject_unknown(fields, &["path", "args"], &context)?;
            let path_value = json::field(fields, "path", &context)?;
            let path_text = json::as_string(path_value, &format!("{context} 的 path"))?;
            let args_value = json::field(fields, "args", &context)?;
            let Json::Array(args_items) = args_value else {
                return Err(format!("{context} 的 args 必须是字符串数组。"));
            };
            let mut args = Vec::with_capacity(args_items.len());
            for item in args_items {
                args.push(json::as_string(item, &format!("{context} 的 args 元素"))?.to_string());
            }

            let (browser, path) = validate_pin_for_slot(Path::new(path_text), slot)?;
            validate_args_for_browser(browser, &args, &context)?;
            Ok(Some(Pin { path, args }))
        }
        _ => Err(format!("配置槽位 {} 必须是 null 或对象。", slot + 1)),
    }
}
