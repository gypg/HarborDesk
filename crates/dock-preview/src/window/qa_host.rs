use super::*;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};

fn owned_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || path.components().any(|component| match component {
            Component::ParentDir => true,
            Component::Normal(name) => {
                let text = name.to_string_lossy();
                text.contains(':') || text.ends_with('.') || text.ends_with(' ')
            }
            _ => false,
        })
    {
        return Err(io::Error::other("测量目录须为本机绝对路径"));
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_attributes() & 0x400 != 0 => {
                return Err(io::Error::other("测量目录不能包含重解析点"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn check_root() -> io::Result<()> {
    telemetry::content::private_desktop()?;
    if env::var_os("HARBORDOCK_CONTENT_PROBE").as_deref() != Some(OsStr::new("owned-private-v1"))
        || env::var_os("HARBORDOCK_REPLAY_INPUT").as_deref() != Some(OsStr::new("1"))
        || env::var_os("HARBORDOCK_PRESENT_TRACE").is_some()
        || env::var_os("HARBORDOCK_COEXIST_ROOT").is_some()
    {
        return Err(io::Error::other("仅允许独立桌面的受控回放"));
    }
    let root = env::current_dir()?;
    owned_path(&root)?;
    let local = root.join("local");
    if root.parent().and_then(Path::parent).is_none()
        || env::var_os("LOCALAPPDATA").as_deref() != Some(local.as_os_str())
    {
        return Err(io::Error::other("测量环境缺少独立根目录"));
    }
    for key in ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "PUBLIC", "PROGRAMDATA", "TEMP", "TMP"] {
        let path = PathBuf::from(env::var_os(key).ok_or_else(|| io::Error::other(key))?);
        owned_path(&path)?;
        if !path.starts_with(&root) || path == root || !path.is_dir() {
            return Err(io::Error::other(key));
        }
    }
    for (key, extension) in [("HARBORDOCK_CONTENT_TRACE", "trace"), ("HARBORDOCK_FRAME_TRACE", "csv")] {
        let Some(path) = env::var_os(key).map(PathBuf::from) else { continue };
        owned_path(&path)?;
        if path.parent() != Some(&root) || path.extension() != Some(OsStr::new(extension)) || path.try_exists()? {
            return Err(io::Error::other(key));
        }
    }
    let data = local.join("HarborDesk");
    let mut pending = vec![data.clone()];
    let mut remaining = 512usize;
    while let Some(directory) = pending.pop() {
        owned_path(&directory)?;
        for entry in fs::read_dir(directory)? {
            remaining = remaining.checked_sub(1).ok_or_else(|| io::Error::other("样本过多"))?;
            let entry = entry?;
            let path = entry.path();
            owned_path(&path)?;
            if entry.file_type()?.is_dir() {
                pending.push(path);
            }
        }
    }
    if data.join("Preferences/data-root.json").try_exists()? {
        return Err(io::Error::other("不允许重定向测量目录"));
    }
    let (prefs, _) = harbor_app_preferences::Store::read_only_in(&local).map_err(io::Error::other)?;
    if prefs.autostart || prefs.update_reminders || !prefs.data_directory.is_empty()
        || !prefs.wallpaper_directory.is_empty() || !prefs.game_programs.is_empty()
    {
        return Err(io::Error::other("请使用隔离的测量配置"));
    }
    Ok(())
}

pub(crate) fn launch(args: &[OsString]) -> Result<(), String> {
    let mode = match args {
        [] => Run::Interactive,
        [flag] if flag == "--edge-dock" => Run::EdgeDock,
        _ => return Err("测量程序只接受 Dock 回放".into()),
    };
    check_root().map_err(|error| error.to_string())?;
    crate::private_wallpaper_qa::arm_from_env()?;
    run(mode)
}

pub(super) unsafe fn filter(dock: HWND, message: u32, parameter: WPARAM, data: LPARAM) -> Option<LRESULT> {
    match message {
        0x85e5 | 0x85e6 => return Some(modern_menu::menu_check_message(dock, message, parameter, data)),
        WM_COMMAND if matches!(parameter, 101..=104 | 140) => return None,
        WM_COMMAND if parameter == harbor_studio::bridge::SYNC_DOCK_BEHAVIOR => {
            let shell = harbor_app_preferences::shell_state::load_from_env();
            with(|ui| ui.apply_behavior(&shell));
            refresh(dock);
        }
        WM_COMMAND if matches!(parameter as u32, 187 | 188 | smooth::STYLE) => {
            let style = match parameter {
                187 => DockStyle::Fusion,
                188 => DockStyle::Classic,
                _ => DockStyle::Smooth,
            };
            with(|ui| {
                ui.set_style(style);
                smooth::poll(ui);
            });
            edge_host::reanchor(dock);
            refresh(dock);
        }
        WM_COMMAND if parameter == smooth::ACTIVITY as usize => {
            smooth::toggle_card(dock);
        }
        WM_TIMER if parameter == RUNNING_POLL_TIMER => {
            if with(smooth::poll) == Some(true) {
                refresh(dock);
            }
        }
        WM_TIMER if parameter == EDGE_SUMMON_TIMER => {
            if with(smooth::tick) == Some(true) {
                InvalidateRect(dock, null(), 0);
            }
        }
        #[cfg(feature = "content-qa")]
        0x85e3 => return Some(smooth::owned_event(dock, parameter, data)),
        #[cfg(feature = "content-qa")]
        0x85e4 => return Some(smooth::owned_layout(dock, parameter, data)),
        WM_TIMER if parameter == TICK => return None,
        WM_SETTINGCHANGE if parameter == 0 && data == 0 && crate::private_wallpaper_qa::armed() => {
            if let Err(error) = crate::private_wallpaper_qa::reload_owned(dock) {
                crate::emit_debug_string(&error);
            }
            crate::wallpaper_blur::wallpaper_changed();
            let system = theme_pref::system_colors();
            with(|ui| ui.palette = ui.theme.palette(system));
            refresh(dock);
        }
        WM_PRINTCLIENT if parameter != 0 && crate::private_wallpaper_qa::armed() => {
            with(|ui| {
                if let Some(live) = ui.live.as_ref() {
                    live.print_client(parameter as HDC);
                }
            });
        }
        WM_MOVE | WM_SHOWWINDOW if crate::private_wallpaper_qa::armed() => return None,
        WM_ERASEBKGND | WM_PAINT | WM_MOUSEMOVE | LEAVE | WM_SIZE | WM_DESTROY
        | FRAME | 0x85e1 | 0x85e2 => return None,
        _ => return Some(DefWindowProcW(dock, message, parameter, data)),
    }
    Some(0)
}

pub(super) unsafe fn replay(dock: HWND, edge: bool) -> Result<(), String> {
    with(|ui| ui.clock = FrameClock::new(dock).ok());
    if edge {
        edge_host::toggle(dock)?;
        edge_host::start(dock);
    }
    ShowWindow(dock, SW_SHOWNOACTIVATE);
    polling::start(dock);
    with(smooth::poll);
    refresh(dock);
    UpdateWindow(dock);
    let mut message = zeroed();
    loop {
        match GetMessageW(&mut message, 0, 0, 0) {
            -1 => return Err(io::Error::last_os_error().to_string()),
            0 => return Ok(()),
            _ => DispatchMessageW(&message),
        };
    }
}
