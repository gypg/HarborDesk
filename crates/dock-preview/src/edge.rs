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
        .map(|d| harbor_app_preferences::resolve_data_root(&d).join("InteractiveDock"))
        .ok_or_else(|| "找不到本地配置目录".into())
}
fn read(dir: &Path) -> Result<Option<Pin>, String> {
    Ok(layout::load(dir)?
        .into_iter()
        .find(|e| e.browser == 0)
        .and_then(|e| e.pin))
}
fn store(dir: &Path, pin: Option<Pin>) -> Result<(), String> {
    store_with_id(dir, pin, None)
}
fn store_with_id(dir: &Path, pin: Option<Pin>, app_id: Option<String>) -> Result<(), String> {
    let mut rows = layout::load(dir)?;
    let entry = Entry {
        browser: 0,
        pin,
        app_id,
    };
    // The dedicated slot reads the first Edge entry; leave every other application,
    // profile and its Shell identity in place when rebinding or resetting this slot.
    if let Some(first) = rows.iter().position(|row| row.browser == 0) {
        if let Some(duplicate) = rows.iter().position(|row| row.same_identity(&entry)) {
            rows.swap(first, duplicate);
        } else {
            rows[first] = entry;
        }
    } else {
        rows.push(entry);
    }
    layout::save(dir, &rows)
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
    let is_link = path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("lnk"));
    // A shortcut without a Shell identity is still a usable browser binding. Never guess
    // a profile-specific AppID or fall through to the default profile's document list.
    let app_id = is_link
        .then(|| harbor_edge_destinations::shortcut_app_id(path))
        .and_then(Result::ok)
        .flatten();
    store_with_id(dir, Some(pin), app_id)?;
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

pub struct DocumentView {
    pub label: String,
    pub pin: Option<Pin>,
    pub snapshot: harbor_edge_destinations::EdgeDestinationSnapshot,
}

pub fn document_view() -> Result<DocumentView, String> {
    Ok(view_for(
        layout::load(&dir()?)?,
        harbor_edge_destinations::read_system_lists,
    ))
}

fn view_for(
    rows: Vec<Entry>,
    lookup: impl FnOnce(&str) -> harbor_edge_destinations::EdgeDestinationSnapshot,
) -> DocumentView {
    use harbor_edge_destinations::{ClosedTabsAvailability, EdgeDestinationSnapshot, ListResult};
    let entry = rows.into_iter().find(|row| row.browser == 0);
    let (pin, id) = entry.map(|row| (row.pin, row.app_id)).unwrap_or_default();
    let label = label(pin.as_ref());
    let snapshot = match (&pin, id) {
        (Some(_), Some(id)) => lookup(&id),
        _ => {
            let state = ListResult::Unavailable {
                reason:
                    "未绑定带系统列表标识的 Edge 快捷方式。可将配置快捷方式拖到 Dock 的 Edge 图标。"
                        .into(),
            };
            EdgeDestinationSnapshot {
                recent: state.clone(),
                frequent: state,
                closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
            }
        }
    };
    DocumentView {
        label,
        pin,
        snapshot,
    }
}

/// Resolve against the binding captured when this document window opened. Rebinding
/// the Dock later must not redirect an already visible list to a different profile.
pub fn open_document(
    pin: Option<Pin>,
    item: &harbor_edge_destinations::Destination,
) -> Result<(), String> {
    let pin = pin.ok_or("没有绑定此列表的 Edge 配置。")?;
    let url = harbor_edge_destinations::document_url(&item.target)?;
    let (exe, args) = verified_spec(Some(pin), || None)?;
    Command::new(exe)
        .args(args)
        .args(["--new-window", &url])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Edge 未能打开所选文档：{e}"))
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
    let (path, mut args) = verified_spec(pin, lookup)?;
    if private {
        args.push("--inprivate".into())
    }
    args.extend(["--new-window".into(), "about:blank".into()]);
    Ok((path, args))
}

fn history_spec(
    pin: Option<Pin>,
    lookup: impl FnOnce() -> Option<PathBuf>,
) -> Result<(PathBuf, Vec<String>), String> {
    let (path, mut args) = verified_spec(pin, lookup)?;
    // Edge 158 may turn an external edge://history/ launch into its network-backed
    // new-tab page. Start the selected profile at a local blank page; the menu
    // tells the user to use Edge's own Ctrl+H command in that window.
    args.extend(["--new-window".into(), "about:blank".into()]);
    Ok((path, args))
}

fn verified_spec(
    pin: Option<Pin>,
    lookup: impl FnOnce() -> Option<PathBuf>,
) -> Result<(PathBuf, Vec<String>), String> {
    let (path, args) = match pin {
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

/// Open the selected Edge profile in a new tab. The Dock menu directs the user
/// to press Ctrl+H in that Edge window because an external edge://history/
/// request can land on Edge's new-tab page. The executable and saved profile
/// arguments are passed directly, without a shell.
pub fn open_history() -> Result<(), String> {
    open_history_with_lookup(find)
}

fn open_history_with_lookup(lookup: impl FnOnce() -> Option<PathBuf>) -> Result<(), String> {
    let (exe, args) = history_spec(read(&dir()?)?, lookup)?;
    Command::new(exe)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Edge 历史页启动失败：{e}"))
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
        link_fixture::write(
            &link,
            &edge,
            r#"--profile-directory="Profile 3""#,
            Some("HarborDesk.Test.Edge.Profile3"),
        );
        assert!(bind_in(&tmp, &link).unwrap().contains("Profile 3"));
        let bound = layout::load(&tmp).unwrap();
        assert_eq!(
            bound[0].app_id.as_deref(),
            Some("HarborDesk.Test.Edge.Profile3")
        );
        assert_eq!(
            bound.iter().map(|r| r.browser).collect::<Vec<_>>(),
            [0, 1, 2]
        );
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
    fn system_list_requires_a_bound_identity_and_keeps_the_original_profile() {
        use harbor_edge_destinations::{
            ClosedTabsAvailability, EdgeDestinationSnapshot, ListResult,
        };
        let pin = Pin {
            path: PathBuf::from(r"C:\QA\msedge.exe"),
            args: vec!["--profile-directory=Profile 7".into()],
        };
        for binding in [None, Some(pin.clone())] {
            let v = view_for(
                vec![Entry {
                    browser: 0,
                    pin: binding,
                    app_id: None,
                }],
                |_| panic!("do not guess a system identity"),
            );
            assert!(matches!(v.snapshot.recent, ListResult::Unavailable { .. }));
        }
        let v = view_for(
            vec![Entry {
                browser: 0,
                pin: Some(pin.clone()),
                app_id: Some("Harbor.Test.Profile.7".into()),
            }],
            |id| {
                assert_eq!(id, "Harbor.Test.Profile.7");
                EdgeDestinationSnapshot {
                    recent: ListResult::Empty,
                    frequent: ListResult::Empty,
                    closed_tabs: ClosedTabsAvailability::NotExposedByApplicationDocumentLists,
                }
            },
        );
        assert_eq!(v.pin, Some(pin));
        assert_eq!(v.label, "Profile 7");
        assert_eq!(v.snapshot.recent, ListResult::Empty);
    }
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

    #[test]
    fn history_spec_opens_selected_profile_and_preserves_bound_profile_argv() {
        let tmp = std::env::temp_dir().join(format!(
            "HarborDock-edge-history-spec-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let exe = tmp.join("msedge.exe");
        std::fs::write(&exe, b"test fixture only").unwrap();

        let (default_exe, default_args) = history_spec(None, || Some(exe.clone())).unwrap();
        assert_eq!(default_exe, exe);
        assert_eq!(default_args, ["--new-window", "about:blank"]);

        let profile = "--profile-directory=QA Edge Profile".to_string();
        let (bound_exe, bound_args) = history_spec(
            Some(Pin {
                path: exe.clone(),
                args: vec![profile.clone()],
            }),
            || panic!("the saved Edge binding must select its own executable"),
        )
        .unwrap();
        assert_eq!(bound_exe, exe);
        assert_eq!(
            bound_args,
            [profile, "--new-window".into(), "about:blank".into()]
        );

        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(tmp).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "run tools/edge_history_smoke.py to supply an isolated desktop and argv recorder"]
    fn edge_history_smoke_launches_default_and_bound_profile_to_owned_recorder() {
        let root = PathBuf::from(
            std::env::var_os("HARBOR_EDGE_HISTORY_QA_ROOT")
                .expect("smoke supplies an isolated fixture root"),
        );
        let local = PathBuf::from(
            std::env::var_os("HARBOR_EDGE_HISTORY_QA_LOCAL")
                .expect("smoke supplies an isolated LOCALAPPDATA"),
        );
        let exe = PathBuf::from(
            std::env::var_os("HARBOR_EDGE_HISTORY_QA_EXE")
                .expect("smoke supplies an owned recorder named msedge.exe"),
        );
        assert!(root.is_absolute() && local.is_absolute() && exe.is_absolute());
        std::env::set_var("LOCALAPPDATA", &local);

        let config_dir = dir().unwrap();
        store(&config_dir, None).unwrap();
        let default_receipt = root.join("default.argv");
        std::env::set_var("HARBOR_EDGE_HISTORY_QA_RECEIPT", &default_receipt);
        open_history_with_lookup(|| Some(exe.clone())).unwrap();
        assert_eq!(
            wait_for_argv_receipt(&default_receipt),
            ["--new-window", "about:blank"]
        );

        let profile = "--profile-directory=QA Edge Profile".to_string();
        store(
            &config_dir,
            Some(Pin {
                path: exe.clone(),
                args: vec![profile.clone()],
            }),
        )
        .unwrap();
        let bound_receipt = root.join("bound.argv");
        std::env::set_var("HARBOR_EDGE_HISTORY_QA_RECEIPT", &bound_receipt);
        open_history_with_lookup(|| {
            panic!("a saved explicit Edge binding must not use the default lookup")
        })
        .unwrap();
        assert_eq!(
            wait_for_argv_receipt(&bound_receipt),
            [profile, "--new-window".into(), "about:blank".into()]
        );
        std::env::remove_var("HARBOR_EDGE_HISTORY_QA_RECEIPT");
    }

    #[cfg(windows)]
    fn wait_for_argv_receipt(path: &Path) -> Vec<String> {
        use std::{
            thread,
            time::{Duration, Instant},
        };

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(text) = std::fs::read_to_string(path) {
                let mut lines = text.lines();
                assert!(lines.next().is_some_and(|line| line.starts_with("image\t")));
                return lines
                    .filter_map(|line| line.strip_prefix("argv\t"))
                    .map(str::to_owned)
                    .collect();
            }
            assert!(
                Instant::now() < deadline,
                "recorder receipt timed out: {path:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Exact current executable/argv for the captured browser-session view.
pub fn bound_pin() -> Result<Pin, String> {
    let (path, args) = verified_spec(read(&dir()?)?, find)?;
    Ok(Pin { path, args })
}
