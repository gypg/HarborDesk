//! One dedicated Edge entry. Only explicitly dropped, validated local Edge shortcuts are accepted.
use harbor_browser_pin::{
    layout::{self, Entry},
    Pin,
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::System::Registry::*;
fn dir() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("HarborDesk").join("InteractiveDock"))
        .ok_or_else(|| "找不到本地配置目录".into())
}
fn read(dir: &Path) -> Result<Option<Pin>, String> {
    Ok(layout::load(dir)?
        .into_iter()
        .find(|e| e.browser == 0)
        .and_then(|e| e.pin))
}
fn store(dir: &Path, pin: Option<Pin>) -> Result<(), String> {
    let _ = layout::load(dir)?;
    layout::save(
        dir,
        &[Entry {
            browser: 0,
            pin,
            app_id: None,
        }],
    )
}
pub fn bind(path: &Path) -> Result<String, String> {
    bind_in(&dir()?, path)
}
fn bind_in(dir: &Path, path: &Path) -> Result<String, String> {
    let (kind, pin) = harbor_browser_pin::resolve_drop(path)?;
    if kind != 0 {
        return Err("请将 Microsoft Edge 程序或其配置快捷方式拖到 Edge 图标上。".into());
    };
    let name = label(Some(&pin));
    store(dir, Some(pin))?;
    Ok(format!("已绑定 Edge：{name}"))
}
pub fn reset() -> Result<(), String> {
    store(&dir()?, None)
}
pub fn label(pin: Option<&Pin>) -> String {
    pin.and_then(|p| p.args.first())
        .and_then(|a| a.strip_prefix("--profile-directory="))
        .unwrap_or("默认配置")
        .to_owned()
}
pub fn current_label() -> Result<String, String> {
    Ok(label(read(&dir()?)?.as_ref()))
}
fn find() -> Option<PathBuf> {
    let key =
        crate::chrome::wide(r"Software\Microsoft\Windows\CurrentVersion\App Paths\msedge.exe");
    let matches = |p: &Path| {
        p.is_absolute()
            && p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("msedge.exe"))
            && p.is_file()
    };
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
            let mut data = vec![0u16; 32768];
            let mut size = (data.len() * 2) as u32;
            if unsafe {
                RegGetValueW(
                    hive,
                    key.as_ptr(),
                    null(),
                    RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | view,
                    null_mut(),
                    data.as_mut_ptr().cast(),
                    &mut size,
                )
            } == 0
            {
                if let Some(n) = data.iter().position(|&v| v == 0) {
                    let mut s = &data[..n];
                    if s.len() >= 2 && s[0] == 34 && s[s.len() - 1] == 34 {
                        s = &s[1..s.len() - 1];
                    }
                    let p = PathBuf::from(OsString::from_wide(s));
                    if matches(&p) {
                        return Some(p);
                    }
                }
            }
        }
    }
    [
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramFiles",
        "LOCALAPPDATA",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .map(|b| PathBuf::from(b).join(r"Microsoft\Edge\Application\msedge.exe"))
    .find(|p| matches(p))
}
fn spec(
    pin: Option<Pin>,
    private: bool,
    lookup: impl FnOnce() -> Option<PathBuf>,
) -> Result<(PathBuf, Vec<String>), String> {
    let (path, mut args) = match pin {
        Some(p) => (p.path, p.args),
        None => (
            lookup().ok_or("未找到 Microsoft Edge，可把它的快捷方式拖到 Edge 图标上。")?,
            Vec::new(),
        ),
    };
    let (kind, verified) = harbor_browser_pin::resolve_drop(&path)?;
    if kind != 0 {
        return Err("绑定的程序不是 Microsoft Edge".into());
    }
    if private {
        args.push("--inprivate".into())
    }
    args.extend(["--new-window".into(), "about:blank".into()]);
    Ok((verified.path, args))
}
pub fn launch(private: bool) -> Result<(), String> {
    let (exe, args) = spec(read(&dir()?)?, private, find)?;
    Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Edge 启动失败：{e}"))
}
#[cfg(test)]
#[path = "../../browser-pin/tests/support/links.rs"]
mod link_fixture;
#[cfg(test)]
mod tests {
    #[test]
    fn dropped_windows_shortcut_binds_only_the_named_edge_profile() {
        use super::*;
        let tmp = std::env::temp_dir().join(format!(
            "HarborDock-link-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&tmp).unwrap();
        let edge = tmp.join("msedge.exe");
        let other = tmp.join("chrome.exe");
        let link = tmp.join("办公.lnk");
        std::fs::write(&edge, b"not an executable").unwrap();
        std::fs::write(&other, b"fixture").unwrap();
        link_fixture::write(&link, &edge, r#"--profile-directory="Profile 3""#, None);
        assert!(bind_in(&tmp, &link).unwrap().contains("Profile 3"));
        assert!(bind_in(&tmp, &other).is_err());
        let (p, args) = spec(read(&tmp).unwrap(), true, || panic!()).unwrap();
        assert!(p.ends_with("msedge.exe"));
        assert_eq!(
            args,
            [
                "--profile-directory=Profile 3",
                "--inprivate",
                "--new-window",
                "about:blank"
            ]
        );
        for p in [edge, other, link, tmp.join("dock-layout-v2.json")] {
            std::fs::remove_file(p).unwrap();
        }
        std::fs::remove_dir(tmp).unwrap();
    }

    use super::*;
    #[test]
    fn explicit_profiles_survive_save_and_keep_their_own_argv() {
        let d = std::env::temp_dir().join(format!("HarborDockP2-edge-{}", std::process::id()));
        std::fs::create_dir(&d).unwrap();
        let exe = d.join("msedge.exe");
        std::fs::write(&exe, b"fixture (never executed)").unwrap();
        for (name, private) in [("Profile 1", true), ("Profile 2", false)] {
            let profile = format!("--profile-directory={name}");
            store(
                &d,
                Some(Pin {
                    path: exe.clone(),
                    args: vec![profile.clone()],
                }),
            )
            .unwrap();
            let (_, a) = spec(read(&d).unwrap(), private, || {
                panic!("wrong browser fallback")
            })
            .unwrap();
            assert_eq!(a[0], profile);
            assert_eq!(a.iter().any(|s| s == "--inprivate"), private);
            assert_eq!(&a[a.len() - 2..], ["--new-window", "about:blank"]);
        }
        std::fs::remove_file(&exe).unwrap();
        assert!(spec(read(&d).unwrap(), true, || panic!(
            "stale pin must not fall back"
        ))
        .is_err());
        store(&d, None).unwrap();
        assert!(read(&d).unwrap().is_none());
        std::fs::remove_file(d.join("dock-layout-v2.json")).unwrap();
        std::fs::remove_dir(d).unwrap();
    }
}
