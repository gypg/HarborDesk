//! Hidden native regression: synthetic backdrop only, profile owned by this check.
use super::*;

pub(super) const CAPTURE_FRAME: u32 = WM_APP + 602;

fn registered(expected: &str, current: &str, input: &str) -> bool {
    expected
        .strip_prefix("HarborThemeQA-")
        .is_some_and(|token| {
            token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        && expected == current
        && current != input
}

unsafe fn desktop_name(handle: isize) -> Result<String, String> {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    let mut bytes = 0;
    GetUserObjectInformationW(handle, UOI_NAME, std::ptr::null_mut(), 0, &mut bytes);
    if !(2..=1024).contains(&bytes) || bytes % 2 != 0 {
        return Err("配色取像桌面名称无效".into());
    }
    let mut units = vec![0u16; bytes as usize / 2];
    if GetUserObjectInformationW(
        handle,
        UOI_NAME,
        units.as_mut_ptr().cast(),
        bytes,
        &mut bytes,
    ) == 0
        || units.pop() != Some(0)
        || units.contains(&0)
    {
        return Err("配色取像桌面名称读取失败".into());
    }
    String::from_utf16(&units).map_err(|_| "配色取像桌面名称无效".into())
}

/// Opt-in capture of our renderer, never a screen DC or another window.
/// Match an exact registered non-input desktop before accessing the output path.
pub(super) unsafe fn capture_current(hwnd: HWND, serial: usize) -> Result<(), String> {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let expected =
        std::env::var("HARBOR_THEME_QA_DESKTOP").map_err(|_| "配色取像未登记".to_owned())?;
    let actual = desktop_name(GetThreadDesktop(GetCurrentThreadId()))?;
    let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
    if input == 0 {
        return Err("配色取像无法核对输入桌面".into());
    }
    let input_name = desktop_name(input);
    CloseDesktop(input);
    if !registered(&expected, &actual, &input_name?) || serial > 10_000 {
        return Err("配色取像只允许已登记的未激活测试桌面".into());
    }
    let root =
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("测试 profile 缺失")?);
    let directory = root.join("temp/theme29-frames");
    if !root.is_absolute() {
        return Err("测试 profile 必须是绝对目录".into());
    }
    let current_view = view(hwnd);
    let frame = gpu_pixels(current_view)?;
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    capture::bmp(
        &directory.join(format!("frame-{serial}.bmp")),
        &frame,
        [current_view.w as usize, current_view.h as usize],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_requires_exact_registered_noninput_desktop() {
        let name = "HarborThemeQA-0123456789abcdef0123456789abcdef";
        assert!(registered(name, name, "Default"));
        assert!(!registered(name, name, name));
        assert!(!registered(name, "Default", "Winlogon"));
        assert!(!registered("Default", "Default", "Winlogon"));
        assert!(!registered(
            "HarborThemeQA-not-owned",
            "HarborThemeQA-not-owned",
            "Default"
        ));
    }
}

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        assert!(self.0.is_absolute());
        assert!(self
            .0
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("harbor-theme-check-"));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) unsafe fn check(hwnd: HWND) -> Result<(), String> {
    if IsWindowVisible(hwnd) != 0 {
        return Err("配色自检窗口必须隐藏".into());
    }
    let scratch = Scratch(
        std::env::temp_dir()
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(format!(
                "harbor-theme-check-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
    );
    let state = theme_pref::State::isolated(&scratch.0);
    with(|ui| {
        ui.theme = state;
        ui.palette = None;
        ui.notice = None;
        ui.selected = None;
    });
    let base = gpu_pixels(View::new(860, 330))?;
    for dpi in [72u32, 96, 120, 144, 192] {
        let current_view = View::new((860 * dpi / 96) as i32, (330 * dpi).div_ceil(96) as i32);
        let mut original = Vec::new();
        for id in [101, 102, 103, 104] {
            command(hwnd, id);
            with(|ui| {
                ui.palette = None;
                ui.notice = None;
            });
            original.push(gpu_pixels(current_view)?);
        }
        for choice in [theme_pref::DARK, theme_pref::LIGHT] {
            input::choice(hwnd, 1, choice);
            with(|ui| ui.notice = None);
            for (index, id) in [101, 102, 103, 104].into_iter().enumerate() {
                command(hwnd, id);
                let themed = gpu_pixels(current_view)?;
                let row = current_view.rect(230., 151., 630., 153.);
                let differs = (row.top..row.bottom).any(|row_y| {
                    (row.left..row.right).any(|row_x| {
                        themed[(row_y * current_view.w + row_x) as usize]
                            != original[index][(row_y * current_view.w + row_x) as usize]
                    })
                });
                if differs != (id != 101) {
                    return Err("配色底板/透明材质像素行为不符".into());
                }
                let hit = with(|ui| ui.scene.hit(390.5, 120.)).flatten();
                if hit != Some(2) {
                    return Err("配色破坏原图标命中".into());
                }
            }
        }
        input::choice(hwnd, 1, theme_pref::ORIGINAL);
        with(|ui| ui.notice = None);
        for (index, id) in [101, 102, 103, 104].into_iter().enumerate() {
            command(hwnd, id);
            if gpu_pixels(current_view)? != original[index] {
                return Err("恢复原版后 GPU 像素不一致".into());
            }
        }
    }
    let system = harbor_dock_theme::SystemColors {
        window: 0,
        text: 0xffffff,
        highlight: 0xffff00,
        highlight_text: 0,
    };
    let mut hc_frames = Vec::new();
    for id in [theme_pref::DARK, theme_pref::LIGHT] {
        command(hwnd, id);
        with(|ui| {
            ui.palette = ui.theme.palette(Some(system));
            ui.notice = None;
        });
        hc_frames.push(gpu_pixels(View::new(860, 330))?);
    }
    if hc_frames[0] != hc_frames[1] {
        return Err("高对比度未覆盖保存配色".into());
    }
    command(hwnd, theme_pref::ORIGINAL);
    command(hwnd, 103);
    with(|ui| {
        ui.palette = None;
        ui.notice = None;
    });
    if gpu_pixels(View::new(860, 330))? != base {
        return Err("配色自检状态未恢复".into());
    }
    crate::write_stdout_line("PASS hidden theme: two palettes, five scales, four materials, original pixels, native commands and unchanged hit geometry")
}
