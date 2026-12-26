//! Production writes target exactly one Run value. QA has an independently
//! generated temporary HKCU key; no path/env override can turn QA into Run.
use crate::startup::{Entry, Observation, StartupBackend};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Com::CoCreateGuid, Registry::*},
};
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "HarborDesk";
const QA_PREFIX: &str = r"Software\HarborDesk.Settings43QA-";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn check(code: u32, action: &str) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("{action}: Win32 {code}"))
    }
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}
fn open(path: &str, access: u32) -> Result<Option<Key>, String> {
    let mut h = 0;
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(path).as_ptr(), 0, access, &mut h) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(code, "RegOpenKeyExW")?;
    Ok(Some(Key(h)))
}
fn create(path: &str) -> Result<(Key, u32), String> {
    let mut h = 0;
    let mut disposition = 0;
    check(
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                null(),
                &mut h,
                &mut disposition,
            )
        },
        "RegCreateKeyExW",
    )?;
    Ok((Key(h), disposition))
}
fn read_value(path: &str, name: &str) -> Result<Entry, String> {
    let Some(h) = open(path, KEY_QUERY_VALUE)? else {
        return Ok(Entry::default());
    };
    let mut kind = 0;
    let mut len = 0;
    let code = unsafe {
        RegQueryValueExW(
            h.0,
            wide(name).as_ptr(),
            null(),
            &mut kind,
            null_mut(),
            &mut len,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(Entry::default());
    }
    check(code, "RegQueryValueExW size")?;
    if len > 65536 {
        return Err("startup value exceeds 64 KiB; preserved".into());
    }
    let mut bytes = vec![0; len as usize];
    check(
        unsafe {
            RegQueryValueExW(
                h.0,
                wide(name).as_ptr(),
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            )
        },
        "RegQueryValueExW data",
    )?;
    bytes.truncate(len as usize);
    Ok(Entry {
        value_type: kind,
        bytes: Some(bytes),
    })
}
fn write_value(path: &str, name: &str, value: &Entry) -> Result<(), String> {
    if let Some(bytes) = &value.bytes {
        if bytes.len() > 65536 {
            return Err("startup value too large".into());
        }
        let (h, _) = create(path)?;
        check(
            unsafe {
                RegSetValueExW(
                    h.0,
                    wide(name).as_ptr(),
                    0,
                    value.value_type,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            },
            "RegSetValueExW",
        )
    } else {
        let Some(h) = open(path, KEY_QUERY_VALUE | KEY_SET_VALUE)? else {
            return Ok(());
        };
        let code = unsafe { RegDeleteValueW(h.0, wide(name).as_ptr()) };
        if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(code, "RegDeleteValueW")
        }
    }
}
pub struct WindowsStartup {
    path: String,
    production: bool,
}
impl WindowsStartup {
    /// Construction and reads have no side effects. The only writer is called
    /// by Session::save_explicit from the settings Save button.
    pub fn production() -> Self {
        Self {
            path: RUN.into(),
            production: true,
        }
    }
}
impl StartupBackend for WindowsStartup {
    fn read(&self) -> Result<Observation, String> {
        let entry = read_value(&self.path, VALUE)?;
        let disabled_by_windows = if self.production {
            let approved = read_value(APPROVED, VALUE)?;
            // Windows uses REG_BINARY with a 12-byte state/timestamp record.
            if let Some(bytes) = approved.bytes {
                if approved.value_type != REG_BINARY || bytes.len() < 12 {
                    return Err("StartupApproved state is unrecognized; no automatic repair".into());
                }
                match bytes[0] {
                    2 | 6 => false,
                    3 | 7 => true,
                    _ => {
                        return Err(
                            "StartupApproved state is unrecognized; no automatic repair".into()
                        )
                    }
                }
            } else {
                false
            }
        } else {
            false
        };
        Ok(Observation {
            entry,
            disabled_by_windows,
        })
    }
    fn compare_exchange(&mut self, expected: &Entry, next: &Entry) -> Result<(), String> {
        if self.production {
            crate::trial::require_daily()?;
        }
        if read_value(&self.path, VALUE)? != *expected {
            return Err("startup value changed externally".into());
        }
        if next == expected {
            return Ok(());
        }
        write_value(&self.path, VALUE, next)?;
        if read_value(&self.path, VALUE)? != *next {
            return Err("startup write readback mismatch".into());
        }
        Ok(())
    }
    fn description(&self) -> &str {
        &self.path
    }
}
/// Owned QA leaf. Closing deletes only this new GUID key, never recursively.
pub struct TemporaryKey {
    path: String,
    closed: bool,
}
impl TemporaryKey {
    pub fn new() -> Result<Self, String> {
        let mut guid: windows_sys::core::GUID = unsafe { zeroed() };
        let result = unsafe { CoCreateGuid(&mut guid) };
        if result < 0 {
            return Err(format!("CoCreateGuid: {result:#x}"));
        }
        let tail = format!(
            "{:08x}{:04x}{:04x}{}",
            guid.data1,
            guid.data2,
            guid.data3,
            guid.data4
                .iter()
                .map(|v| format!("{v:02x}"))
                .collect::<String>()
        );
        let path = format!("{QA_PREFIX}{tail}");
        let (_, disposition) = create(&path)?;
        if disposition != REG_CREATED_NEW_KEY {
            return Err("QA GUID key already exists; refused".into());
        }
        Ok(Self {
            path,
            closed: false,
        })
    }
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn backend(&self) -> WindowsStartup {
        WindowsStartup {
            path: self.path.clone(),
            production: false,
        }
    }
    pub fn put_neighbor(&self, entry: &Entry) -> Result<(), String> {
        write_value(&self.path, "NeighborSentinel", entry)
    }
    pub fn neighbor(&self) -> Result<Entry, String> {
        read_value(&self.path, "NeighborSentinel")
    }
    pub fn put_owned(&self, entry: &Entry) -> Result<(), String> {
        write_value(&self.path, VALUE, entry)
    }
    pub fn owned(&self) -> Result<Entry, String> {
        read_value(&self.path, VALUE)
    }
    pub fn close(mut self) -> Result<(), String> {
        self.cleanup()
    }
    fn cleanup(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let tail = self
            .path
            .strip_prefix(QA_PREFIX)
            .ok_or("invalid QA prefix")?;
        if tail.len() != 32 || !tail.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("invalid QA GUID".into());
        }
        check(
            unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.path).as_ptr()) },
            "RegDeleteKeyW QA",
        )?;
        if open(&self.path, KEY_QUERY_VALUE)?.is_some() {
            return Err("QA key remains after cleanup".into());
        }
        self.closed = true;
        Ok(())
    }
}
impl Drop for TemporaryKey {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.cleanup();
        }
    }
}
