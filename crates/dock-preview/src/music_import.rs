//! Explicit, queue-only CLI import. Opening and playback are separate user actions.
use harbor_music_library::MusicLibrary;
use std::{ffi::OsString, path::Path};

const MAX_SELECTION: usize = 256;

fn check_size(count: usize) -> Result<(), String> {
    if !(1..=MAX_SELECTION).contains(&count) {
        return Err(format!(
            "--music-add 需要 1 至 {MAX_SELECTION} 个本地音频文件路径。"
        ));
    }
    Ok(())
}

pub(super) fn run(files: &[OsString]) -> Result<(), String> {
    check_size(files.len())?;
    let mut queue =
        MusicLibrary::open_default().map_err(|e| format!("无法读取本地音乐队列：{e}"))?;
    let result = queue
        .add_selected_files(files.iter().map(Path::new))
        .map_err(|e| format!("音乐队列未保存：{e}"))?;
    let invalid = result.skipped() - result.duplicates;
    crate::write_stdout_line(&format!(
        "新增 {} 首，已在队列 {} 首，其他跳过 {} 项。",
        result.added, result.duplicates, invalid
    ))?;
    if result.added == 0 && result.duplicates == 0 {
        return Err("没有可导入的本地音频文件。".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn explicit_selection_is_bounded_before_touching_the_profile() {
        for count in [0, 257, usize::MAX] {
            assert!(super::check_size(count).is_err());
        }
        for count in [1, 17, 256] {
            assert!(super::check_size(count).is_ok());
        }
    }
}
