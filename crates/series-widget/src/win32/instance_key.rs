use harbor_todo_core::CivilDate;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

pub(super) fn today() -> Result<CivilDate, String> {
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut local) };
    CivilDate::new(local.wYear, local.wMonth as u8, local.wDay as u8)
        .map_err(|_| "系统本地公历日期无效".to_owned())
}

pub(super) fn stable_date_key(text: &str) -> String {
    match crate::model::parse_date(text) {
        Ok(date) => date.to_string(),
        Err(_) => {
            let hash = text.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            format!("invalid-{hash:016x}")
        }
    }
}

pub(super) fn date_instance_directory(root: &Path, key: &str) -> PathBuf {
    root.join("TaskSeries").join("Date").join(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_identity_is_profile_local_even_for_invalid_input() {
        let base = Path::new(r"C:\example\HarborDesk");
        assert_eq!(stable_date_key("2024-02-29"), "2024-02-29");
        let bad = stable_date_key(r"..\wrong/date:29");
        assert!(bad.starts_with("invalid-") && bad.len() == 24);
        assert_eq!(bad, stable_date_key(r"..\wrong/date:29"));
        assert_ne!(bad, stable_date_key("2023-02-29"));
        assert_eq!(
            date_instance_directory(base, &bad).parent(),
            Some(base.join("TaskSeries/Date").as_path())
        );
    }
}
