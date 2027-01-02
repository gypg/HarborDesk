#![cfg_attr(windows, windows_subsystem = "windows")]
mod actions;
mod widget_monitor;
mod browser;
mod callback_handoff;
mod reminders;
mod capture;
mod chrome;
mod desktop_guard;
mod desktop_icons;
mod edge;
mod foreground;
mod frame_clock;
mod launcher;
mod live;
mod music_import;
mod pin_art;
mod render;
mod running_apps;
mod scene;
mod support;
mod taskbar;
mod telemetry;
#[cfg(feature = "content-qa")]
mod private_wallpaper_qa;
mod wallpaper_blur;
mod window;
use harbor_dock_core::reflection::Edge;
use harbor_dock_optics::Mode;
use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
};
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Expected stdio errors for a Windows GUI-subsystem binary (`windows_subsystem = "windows"`):
/// - `BrokenPipe` / Win32 `ERROR_BROKEN_PIPE` (109) / `ERROR_NO_DATA` (232): parent closed the pipe early.
/// - Win32 `ERROR_INVALID_HANDLE` (6): launched without an attached console or redirected stdio.
fn is_benign_stdio_error(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::BrokenPipe
        || matches!(err.raw_os_error(), Some(6 | 109 | 232))
}

fn write_line_to<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    match writeln!(writer, "{text}").and_then(|()| writer.flush()) {
        Ok(()) => Ok(()),
        Err(err) if is_benign_stdio_error(&err) => Ok(()),
        Err(err) => Err(err),
    }
}

fn write_stdout_to<W: Write>(writer: &mut W, text: &str) -> Result<(), String> {
    write_line_to(writer, text).map_err(|e| format!("stdout 写入失败：{e}"))
}

fn write_stderr_to<W: Write>(writer: &mut W, text: &str) -> Result<(), String> {
    write_line_to(writer, text).map_err(|e| format!("stderr 写入失败：{e}"))
}

pub(crate) fn write_stdout_line(text: &str) -> Result<(), String> {
    let mut out = io::stdout().lock();
    write_stdout_to(&mut out, text)
}

pub(crate) fn write_stderr_line(text: &str) -> Result<(), String> {
    let mut err = io::stderr().lock();
    write_stderr_to(&mut err, text)
}

/// Non-recursive, panic-free last-resort diagnostic channel when `stderr` itself fails
/// with a non-benign I/O error (e.g., `PermissionDenied` or Win32 `ERROR_DISK_FULL`).
pub(crate) fn emit_debug_string(text: &str) {
    #[cfg(windows)]
    {
        extern "system" {
            fn OutputDebugStringW(lp_output_string: *const u16);
        }
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { OutputDebugStringW(wide.as_ptr()) };
    }
    #[cfg(not(windows))]
    {
        let _ = text;
    }
}

fn report_main_error<W: Write>(stderr: &mut W, error: &str) -> (Result<(), String>, String) {
    let stderr_result = write_stderr_to(stderr, error);
    let detail = match &stderr_result {
        Ok(()) => error.to_string(),
        Err(io_err) => format!("{error}\n({io_err})"),
    };
    (stderr_result, detail)
}

fn process_component_role(args: &[OsString]) -> String {
    let Some(first) = args.first().and_then(|s| s.to_str()) else {
        return "dock".to_string();
    };
    if !first.starts_with("--") {
        return "dock".to_string();
    }
    let raw = first.trim_start_matches("--");
    if raw.is_empty() {
        "dock".to_string()
    } else {
        raw.to_ascii_lowercase()
    }
}
const USAGE: &str = concat!(
    "HarborDock [--try [--build-info] | --version | --build-info | --support-scope | --login-callback URI [--window TITLE] | --edge-dock [--edge bottom/top/left/right] [--mode transparent/frosted/liquid/solid] | --windowed | --launcher | --spotlight | --window-overview | --clock | --clock-check | ",
    "--calendar | --calendar-check | --widget-style-check | --countdown-days | --countdown-days-check | ",
    "--backup-profile 新文件.hdbak | --restore-profile 文件.hdbak 空目录 | --recover-desktop | ",
    "--todo | --todo-today | --todo-date YYYY-MM-DD | --todo-check | --todo-store-check 绝对目录 | --todo-legacy-export 绝对目录 新文件 | ",
    "--subtasks 父待办UUID | --subtasks-check | ",
    "--almanac | --almanac-date YYYY-MM-DD | --almanac-check | ",
    "--moments [本地媒体路径 ...] | --moments-check | ",
    "--music | --activity-island | --activity-island-check | --music-online --profile 绝对目录 --config 绝对JSON [--hidden] [--state-report 绝对JSON] [--visual-config 绝对JSON] | --music-add 本地音频路径 ... | --music-check | ",
    "--wallpaper | --wallpaper-check | --organizer | --organizer-controlled 状态目录 User来源 Public来源 | --organizer-check [新QA目录] | --performance | --performance-check | --spectrum | --spectrum-check | ",
    "--desktop-icons | --desktop-icons-check | --taskbar | --taskbar-context | --taskbar-check | --theme [dark-violet|light-blue|original] | --theme-check | ",
    "--updates | --updates-check | --updates-public-check | --account [参数...] | --account-check [新绝对目录] | --account-platform-probe [--config 绝对JSON] | --capture | --capture-check | --studio [页签] | --studio-check | --quick-center [--anchor=L,T,R,B] | --settings | --settings-check | ",
    "--edge-documents | --edge-documents-check | --browser-closed-binding JSON | --browser-session-dump JSON | --browser-sessions-check 新目录 | ",
    "--recurring | --recurring-date YYYY-MM-DD | --recurring-check | ",
    "--pomodoro | --pomodoro-check | --weather | --weather-check | --weather-provider-check | ",
    "--self-check | --display-check | --tray-frames 新目录 | --tray-display-frames 新目录 | ",
    "--pin-drop-check 新目录 | --control-center | --gpu-frames 新目录 | --capture 新目录 | ",
    "--motion 新目录 | --window-shot 新文件.bmp | ",
    "--snapshot 新文件.bmp rest/hover/return transparent/frosted/liquid/solid DPI]"
);
fn parse_edge(raw: &OsString) -> Option<Edge> {
    match raw.to_str() {
        Some("bottom") => Some(Edge::Bottom),
        Some("top") => Some(Edge::Top),
        Some("left") => Some(Edge::Left),
        Some("right") => Some(Edge::Right),
        _ => None,
    }
}
fn parse_mode(raw: &OsString) -> Option<Mode> {
    match raw.to_str() {
        Some("transparent") => Some(Mode::Transparent),
        Some("frosted") => Some(Mode::Frosted),
        Some("liquid") => Some(Mode::Liquid),
        Some("solid") => Some(Mode::Solid),
        _ => None,
    }
}
fn parse_edge_dock_args(rest: &[OsString]) -> Result<(Edge, Option<Mode>), String> {
    let mut edge = Edge::Bottom;
    let mut mode = None;
    let mut i = 0;
    while i < rest.len() {
        match rest.get(i).and_then(|s| s.to_str()) {
            Some("--edge") => {
                edge = rest.get(i + 1).and_then(parse_edge).ok_or(USAGE)?;
                i += 2;
            }
            Some("--mode") => {
                mode = Some(rest.get(i + 1).and_then(parse_mode).ok_or(USAGE)?);
                i += 2;
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok((edge, mode))
}
fn is_dock_host_args(args: &[OsString]) -> bool {
    match args {
        [] => true,
        [a] if a == "--windowed" || a == "--edge-dock" || a == "--startup" => true,
        [a, rest @ ..] if a == "--edge-dock" => parse_edge_dock_args(rest).is_ok(),
        _ => false,
    }
}

fn verified_dock_window() -> Result<isize, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let cls: Vec<u16> = "HarborDesk.IndependentDock.Interactive"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) };
    if hwnd != 0 {
        harbor_studio::verify_running_copy(hwnd)?;
    }
    Ok(hwnd)
}

fn forward_to_running_dock(cmd_id: usize) -> Result<bool, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_COMMAND};
    let hwnd = verified_dock_window()?;
    if hwnd == 0 {
        return Ok(false);
    }
    if unsafe { PostMessageW(hwnd, WM_COMMAND, cmd_id, 0) } == 0 {
        return Err("无法通知正在运行的 HarborDock，请从托盘退出后重试。".into());
    }
    Ok(true)
}
fn should_show_gui_error(args: &[OsString]) -> bool {
    match args {
        [] => true,
        [a] => matches!(
            a.to_str(),
            Some(
                "--clock"
                    | "--calendar"
                    | "--countdown-days"
                    | "--pomodoro"
                    | "--todo"
                    | "--todo-today"
                    | "--almanac"
                    | "--moments"
                    | "--music"
                    | "--activity-island"
                    | "--settings"
                    | "--performance"
                    | "--spectrum"
                    | "--updates"
                    | "--capture"
                    | "--wallpaper"
                    | "--edge-documents"
                    | "--recurring"
                    | "--launcher"
                    | "--spotlight"
                    | "--window-overview"
                    | "--try"
                    | "--edge-dock"
                    | "--windowed"
                    | "--organizer"
                    | "--desktop-icons"
                    | "--taskbar"
                    | "--account"
                    | "--weather"
                    | "--control-center"
                    | "--studio"
                    | "--quick-center"
            )
        ),
        [a, rest @ ..] if a == "--edge-dock" => parse_edge_dock_args(rest).is_ok(),
        [a, _] if a == "--studio" => true,
        [a, rest @ ..] if a == "--account" => !rest.iter().any(|arg| {
            matches!(
                arg.to_str(),
                Some("--hidden" | "--smoke-report" | "--lifecycle-report")
            )
        }),
        [a, anchor] if a == "--control-center" || a == "--quick-center" => anchor
            .to_str()
            .and_then(harbor_control_center::parse_anchor)
            .is_some(),
        [a, ..] if a == "--moments" => true,
        [a, _]
            if a == "--subtasks"
                || a == "--todo-date"
                || a == "--almanac-date"
                || a == "--recurring-date" =>
        {
            true
        }
        [a, _, _, _] if a == "--organizer-controlled" => true,
        _ => false,
    }
}
fn run(args: &[OsString]) -> Result<(), String> {
    use harbor_app_preferences::trial;
    if let [flag, parameters @ ..] = args {
        if flag == desktop_guard::MODE {
            return desktop_guard::watch(parameters);
        }
    }
    if trial::active() && matches!(args.first().and_then(|flag| flag.to_str()),
        Some("--settings" | "--taskbar" | "--desktop-icons" | "--wallpaper" | "--recover-desktop" | "--updates")) {
        return Err(trial::READ_ONLY.into());
    }
    if let [a, rest @ ..] = args {
        if a == "--edge-dock" {
            parse_edge_dock_args(rest)?;
        }
    }
    let login = matches!(args, [flag] if flag == "--startup");
    if login || args.is_empty() {
        harbor_app_preferences::runtime_log::info("desktop-session", format!("收到启动请求：登录入口={login} 版本={VERSION}"));
    }
    if login {
        trial::require_daily()?;
        if verified_dock_window()? != 0 {
            return Ok(());
        }
        harbor_studio::desktop_tools::session::wait_at_login();
    }
    match args {
        [flag] if flag == "--startup" && verified_dock_window()? != 0 => return Ok(()),
        [] if forward_to_running_dock(191)? => return Ok(()),
        [a] if a == "--edge-dock" && forward_to_running_dock(192)? => return Ok(()),
        [flag] if flag == "--windowed" => { verified_dock_window()?; }
        [flag, _, ..] if flag == "--edge-dock" => { verified_dock_window()?; }
        _ => {}
    }
    let is_dock_host = is_dock_host_args(args);
    let recovery = matches!(args, [flag] if flag == "--recover-desktop");
    let _desktop_owner = if (is_dock_host || recovery) && !trial::active() {
        Some(desktop_guard::claim()?)
    } else {
        None
    };
    if recovery {
        if verified_dock_window()? != 0 {
            return Err("请先退出正在运行的 HarborDock，再执行桌面恢复".into());
        }
        harbor_studio::desktop_tools::session::recover_abandoned()?;
        return write_stdout_line("PASS released recorded desktop changes");
    }
    if is_dock_host && verified_dock_window()? == 0 {
        harbor_studio::desktop_tools::session::capture_startup();
        if let Err(error) = harbor_studio::desktop_tools::session::recover_abandoned() {
            harbor_app_preferences::runtime_log::error("desktop-recovery", error);
        }
    }
    let _reminder_background = if is_dock_host {
        reminders::background().inspect_err(|error| {
            harbor_app_preferences::runtime_log::warn("reminders", error);
        }).ok()
    } else { None };
    if let Some(result)=widget_monitor::entry(args){return result;}
    let _browser_sessions = if is_dock_host {
        browser::start_service().unwrap_or_else(|error| {
            harbor_app_preferences::runtime_log::warn("browser-sessions", error);
            None
        })
    } else { None };
    match if login { &[][..] } else { args } {
        [a, rest @ ..] if a == "--account" => {
            harbor_account_panel::run(rest).map_err(|e| e.to_string())
        }
        [a] if a == "--account-check" => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir()
                .join(format!("harbordock-account-check-{}-{stamp}", std::process::id()));
            harbor_account_panel::self_check(&dir).map_err(|e| e.to_string())?;
            write_stdout_line(&format!(
                "PASS hidden native account panel: signed-out state, real HWND, worker shutdown and check.json at {}",
                dir.display()
            ))
        }
        [a, dir] if a == "--account-check" => {
            harbor_account_panel::self_check(Path::new(dir)).map_err(|e| e.to_string())?;
            write_stdout_line(&format!(
                "PASS hidden native account panel: signed-out state, real HWND, worker shutdown and check.json at {}",
                Path::new(dir).display()
            ))
        }
        [a] if a == "--account-platform-probe" => {
            let report = harbor_account_panel::probe_platform(None).map_err(|e| e.to_string())?;
            write_stdout_line(&serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
        }
        [a, flag, path] if a == "--account-platform-probe" && flag == "--config" => {
            let report = harbor_account_panel::probe_platform(Some(Path::new(path)))
                .map_err(|e| e.to_string())?;
            write_stdout_line(&serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
        }
        [a] if a == "--settings" => harbor_settings_panel::run(),
        [a] if a == "--studio" => {
            if forward_to_running_dock(169)? {
                return Ok(());
            }
            match harbor_studio::run_studio(None) {
                Err(e) if e == "WEBVIEW2_MISSING" && !trial::active() => harbor_settings_panel::run(),
                other => other,
            }
        }
        [a, page] if a == "--studio" => {
            if let Some(page_str) = page.to_str() {
                let code = harbor_studio::bridge::studio_page_to_code(page_str);
                if forward_to_running_dock(200 + code)? {
                    return Ok(());
                }
            }
            match harbor_studio::run_studio(page.to_str()) {
                Err(e) if e == "WEBVIEW2_MISSING" && !trial::active() => harbor_settings_panel::run(),
                other => other,
            }
        }
        [a, kind] if a == "--glass-widget" => {
            harbor_studio::run_glass_widget(kind.to_str().unwrap_or("clock"))
        }
        [a] if a == "--studio-check" => {
            let msg = harbor_studio::self_check()?;
            write_stdout_line(&msg)
        }
        [a] if a == "--wallpaper-network-check" => {
            write_stdout_line(&harbor_studio::network_acceleration::direct_network_check()?)
        }
        [a] if a == "--settings-check" => {
            harbor_settings_panel::self_check()?;
            write_stdout_line("PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves")
        }
        [a] if a == "--activity-island" => {
            if forward_to_running_dock(174)? {
                return Ok(());
            }
            harbor_studio::run_activity_island()
        }
        [a] if a == "--activity-island-check" => harbor_activity_island::self_check(),
        [a] if a == "--spectrum" => harbor_audio_spectrum_panel::run(),
        [a] if a == "--spectrum-check" => harbor_audio_spectrum_panel::self_check(),
        [a] if a == "--widget-style-check" => {
            harbor_calendar_widget::style42_check()?;
            harbor_countdown_days::style42_check()?;
            write_stdout_line("PASS widget-style42 native matrices and lifecycle")
        }
        [a, root] if a == "--todo-store-check" => {
            let count = reminders::check_store(Path::new(root))?;
            write_stdout_line(&format!("PASS validated todo store: {count} task identities"))
        }
        [flag, target] if flag == "--backup-profile" => {
            let local = harbor_app_preferences::local_app_data_from_env().ok_or("LOCALAPPDATA unavailable")?;
            harbor_studio::backup::export(&local, Path::new(target))?;
            write_stdout_line("PASS profile backup")
        }
        [flag, source, target] if flag == "--restore-profile" => {
            harbor_studio::backup::restore(Path::new(source), Path::new(target))?;
            write_stdout_line("PASS profile restored to isolated folder")
        }
        [a, root, destination] if a == "--todo-legacy-export" => {
            reminders::export_legacy(Path::new(root), Path::new(destination))?;
            write_stdout_line("PASS legacy todo snapshot: source preserved and new v1 export")
        }
        [a, encoded] if a == "--browser-closed-binding" => browser::run(encoded.to_str().ok_or("浏览器配置编码无效")?),
        [a, encoded] if a == "--browser-session-dump" => {
            write_stdout_line(
                &serde_json::to_string(&browser::inspect(encoded.to_str().ok_or("浏览器配置编码无效")?)?)
                    .map_err(|e| e.to_string())?,
            )
        }
        [a, root] if a == "--browser-sessions-check" => {
            browser::check(Path::new(root))?;
            write_stdout_line("PASS native closed-session controls, captured profile and natural close")
        }
        [] => widget_monitor::default_run(|| window::run(window::Run::Interactive)),
        [a] if a == "--theme" => window::theme_cli(None),
        [a, value] if a == "--theme" => {
            window::theme_cli(Some(value.to_str().ok_or("配色参数必须为文本")?))
        }
        [a] if a == "--theme-check" => window::run(window::Run::ThemeCheck),
        [a] if a == "--taskbar" => taskbar::run(),
        [a] if a == "--taskbar-context" => {
            write_stdout_line(harbor_taskbar34_live::context::route().label())
        }
        [a] if a == "--taskbar-check" => {
            taskbar::self_check()?;
            write_stdout_line("PASS taskbar: isolated preview, adjacent flag preserved and journal cleared; zero system setters")
        }
        [a] if a == "--desktop-icons" => desktop_icons::run(),
        [a] if a == "--desktop-icons-check" => {
            harbor_desktop_icon_visibility::self_check()?;
            write_stdout_line("PASS desktop icons: synthetic Shell transaction and clean restoration; no system changes")
        }
        [flag] if flag == "--window-overview" => {
            if forward_to_running_dock(harbor_studio::bridge::OPEN_WINDOW_OVERVIEW)? {
                return Ok(());
            }
            window::run_window_overview()
        }
        [flag] if flag == "--spotlight" => {
            if forward_to_running_dock(harbor_studio::bridge::OPEN_SPOTLIGHT)? {
                return Ok(());
            }
            match harbor_studio::run_spotlight() {
                Err(error) if error == "WEBVIEW2_MISSING" => launcher::run(),
                result => result,
            }
        }
        [a] if a == "--launcher" => {
            if forward_to_running_dock(180)? {
                return Ok(());
            }
            match harbor_studio::run_launcher() {
                Err(e) if e == "WEBVIEW2_MISSING" => launcher::run(),
                other => other,
            }
        }
        [a] if a == "--edge-documents" => {
            let edge::DocumentView {
                label,
                pin,
                snapshot,
            } = edge::document_view()?;
            harbor_edge_document_panel::run(&label, snapshot, move |item| {
                edge::open_document(pin.clone(), item)
            })
        }
        [a] if a == "--edge-documents-check" => {
            harbor_edge_document_panel::self_check()?;
            write_stdout_line("PASS isolated Shell document controls, separate Recent/Frequent lists and explicit open")
        }
        [a] if a == "--music" => harbor_music_panel::run(),
        [a, profile_flag, profile, config_flag, config, rest @ ..]
            if a == "--music-online" && profile_flag == "--profile" && config_flag == "--config" =>
        {
            let (rest, visual) = match rest {
                [before @ .., flag, path] if flag == "--visual-config" =>
                    (before, Some(Path::new(path))),
                _ => (rest, None),
            };
            let (visible, report) = match rest {
                [] => (true, None),
                [flag] if flag == "--hidden" => (false, None),
                [flag, path] if flag == "--state-report" => (true, Some(Path::new(path))),
                [hidden, flag, path] if hidden == "--hidden" && flag == "--state-report" =>
                    (false, Some(Path::new(path))),
                _ => return Err(USAGE.into()),
            };
            let profile = Path::new(profile);
            let config = Path::new(config);
            if !profile.is_absolute() || !config.is_absolute()
                || report.is_some_and(|path| !path.is_absolute())
                || visual.is_some_and(|path| !path.is_absolute())
            {
                return Err("online music requires absolute profile/config/report paths".into());
            }
            harbor_music_panel::run_music50_visual(profile, config, visual, visible, report)
        }
        // The existing two-argument `--capture <new directory>` below still
        // exports the Dock rendering fixtures; it never opens the editor.
        [a] if a == "--capture" => harbor_capture_panel::run(),
        [a] if a == "--capture-check" => {
            harbor_capture_panel::self_check()?;
            write_stdout_line("PASS hidden screenshot editor: generated image, crop, annotations and explicit PNG save")
        }
        [a] if a == "--performance" => harbor_performance_panel::run_for_profile(
            harbor_activity_island::Profile::default_profile()?.key(),
        ),
        [a] if a == "--updates" => harbor_update_panel::run(VERSION),
        [a] if a == "--updates-check" => {
            harbor_update_panel::self_check()?;
            write_stdout_line("PASS hidden update panel + host reminder session: explicit check, version offers, failure recovery, resume and close")
        }
        [a] if a == "--updates-public-check" => {
            let report = harbor_update_panel::check_public_catalog(
                VERSION,
                harbor_update_panel::CHECK_TIMEOUT,
            )?;
            write_stdout_line(&format!(
                "PASS public update catalog check: status={} current={} latest={} url={} detail={}",
                report.status,
                report.current_version,
                report.latest_version.as_deref().unwrap_or("none"),
                report.url,
                report.detail
            ))
        }
        [a] if a == "--performance-check" => {
            harbor_performance_panel::self_check()?;
            write_stdout_line("PASS hidden performance panel: system CPU and physical memory, pause and resume sampling")
        }
        [a] if a == "--wallpaper" => match harbor_studio::run_studio(Some("wallpapers")) {
            Err(e) if e == "WEBVIEW2_MISSING" => harbor_wallpaper_panel::run(),
            other => other,
        },
        [a] if a == "--wallpaper-check" => {
            harbor_wallpaper_panel::self_check()?;
            write_stdout_line("PASS isolated multi-monitor wallpaper manager and restore with native controls")
        }
        [a] if a == "--organizer" => harbor_icon_collections::run_panel(None),
        [a, state, user, public] if a == "--organizer-controlled" => {
            let roots = harbor_icon_collections::desktop::DesktopRoots::controlled(
                user.into(),
                public.into(),
            )?;
            harbor_icon_collections::run_controlled(Path::new(state), roots)
        }
        [a] if a == "--organizer-check" => {
            let temp = std::env::temp_dir().join(format!(
                "harbor-organizer-check-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            let result = harbor_icon_collections::run_parity_qa(&temp);
            let _ = std::fs::remove_dir_all(&temp);
            let report = result?;
            write_stdout_line(&serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
        }
        [a, dir] if a == "--organizer-check" => {
            let report = harbor_icon_collections::run_parity_qa(Path::new(dir))?;
            write_stdout_line(&serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?)
        }
        [a] if a == "--music-check" => {
            harbor_music_panel::self_check()?;
            write_stdout_line("PASS isolated local music queue and native controls")
        }
        [a, files @ ..] if a == "--music-add" => music_import::run(files),
        [a] if a == "--edge-dock" => widget_monitor::default_run(|| window::run(window::Run::EdgeDock)),
        [a, rest @ ..] if a == "--edge-dock" => {
            let (edge, mode) = parse_edge_dock_args(rest)?;
            widget_monitor::default_run(|| window::run(window::Run::EdgeDockOn { edge, mode }))
        }
        [a] if a == "--windowed" => widget_monitor::default_run(|| window::run(window::Run::Windowed)),
        [a] if a == "--clock" => harbor_clock_widget::run(),
        [a] if a == "--calendar" => harbor_calendar_widget::run(),
        [a] if a == "--countdown-days" => harbor_countdown_days::run(),
        [a] if a == "--pomodoro" => harbor_pomodoro_widget::run(),
        [a] if a == "--todo" => harbor_todo_widget::run_all(),
        [a] if a == "--todo-today" => harbor_todo_widget::run_today(),
        [a, parent] if a == "--subtasks" => {
            harbor_subtasks_widget::run_for(parent.to_str().ok_or("子任务需要父待办的 UUID。")?)
        }
        [a] if a == "--subtasks-check" => {
            harbor_subtasks_widget::self_check()?;
            write_stdout_line("PASS parent-scoped subtask checklist and native controls")
        }
        [a] if a == "--almanac" => harbor_almanac_widget::run(),
        [a] if a == "--recurring" => harbor_series_widget::run(),
        [a, date] if a == "--recurring-date" => {
            harbor_series_widget::run_date(date.to_str().ok_or("重复待办日期须为 YYYY-MM-DD")?)
        }
        [a] if a == "--recurring-check" => {
            harbor_series_widget::self_check()?;
            write_stdout_line("PASS recurring task rule editor, date projections and native controls")
        }
        [a] if a == "--moments" => harbor_moments_widget::run(),
        [a, files @ ..] if a == "--moments" => {
            if files.len() > 60 {
                return Err("每次最多可向时光添加 60 个本地媒体文件。".into());
            }
            let paths: Vec<_> = files.iter().map(std::path::PathBuf::from).collect();
            harbor_moments_widget::run_with_files(&paths)
        }
        [a] if a == "--moments-check" => {
            harbor_moments_widget::self_check()?;
            write_stdout_line("PASS local moments library and native playback window checks")
        }
        [a, day] if a == "--almanac-date" => {
            harbor_almanac_widget::run_date(day.to_str().ok_or("黄历日期必须是 YYYY-MM-DD 文本")?)
        }
        [a] if a == "--almanac-check" => {
            harbor_almanac_widget::self_check()?;
            write_stdout_line("PASS offline almanac rules, date bounds and native controls")
        }
        [a, day] if a == "--todo-date" => {
            harbor_todo_widget::run_date(day.to_str().ok_or("日期必须是 YYYY-MM-DD 文本")?)
        }
        [a] if a == "--todo-check" => {
            harbor_todo_widget::self_check()?;
            write_stdout_line("PASS shared task rules, native views and reminder claims")
        }
        [a] if a == "--pomodoro-check" => {
            harbor_pomodoro_widget::self_check()?;
            write_stdout_line("PASS pomodoro rules and hidden native controls")
        }
        [a] if a == "--countdown-days-check" => {
            harbor_countdown_days::self_check()?;
            write_stdout_line("PASS countdown-days rules, storage and hidden native controls")
        }
        [a] if a == "--calendar-check" => {
            harbor_calendar_widget::self_check()?;
            write_stdout_line("PASS calendar rules and hidden native controls")
        }
        [a] if a == "--clock-check" => {
            harbor_clock_widget::self_check()?;
            write_stdout_line("PASS clock rules, native controls and in-window expiry")
        }
        [a] if a == "--weather" => harbor_weather_panel::run(),
        [a] if a == "--weather-provider-check" => {
            let now = harbor_weather_panel::weather_provider_check().map_err(|err| {
                format!(
                    "weather-provider-check failed: category={}; detail={}",
                    err.kind(),
                    err.user_message()
                )
            })?;
            write_stdout_line(&format!(
                "weather-provider-check ok: Beijing 39.90420,116.40740; temperature={:.1}C; humidity={}%",
                now.temperature_c, now.humidity_pct
            ))
        }
        [a] if a == "--weather-check" => {
            harbor_weather_panel::self_check()?;
            write_stdout_line("PASS weather offline and hidden-window checks")
        }
        [a] if a == "--display-check" => window::run(window::Run::DisplayCheck),
        [a, d] if a == "--pin-drop-check" => window::run(window::Run::PinDrop(Path::new(d))),
        [a, d] if a == "--tray-display-frames" => {
            harbor_control_center::tray_display_frames(Path::new(d))
        }
        [a, d] if a == "--tray-frames" => harbor_control_center::tray_frames(Path::new(d)),
        [a] if a == "--control-center" => harbor_control_center::run_visual(None),
        [a, b] if a == "--control-center" => {
            let r = b
                .to_str()
                .and_then(harbor_control_center::parse_anchor)
                .ok_or(USAGE)?;
            harbor_control_center::run_visual(Some(r))
        }
        [a] if a == "--quick-center" => {
            if forward_to_running_dock(152)? {
                return Ok(());
            }
            match harbor_studio::run_quick_center(None) {
                Err(e) if e == "WEBVIEW2_MISSING" => harbor_control_center::run_visual(None),
                other => other,
            }
        }
        [a, b] if a == "--quick-center" => {
            let r = b
                .to_str()
                .and_then(harbor_control_center::parse_anchor)
                .ok_or(USAGE)?;
            match harbor_studio::run_quick_center(Some([r.left, r.top, r.right, r.bottom])) {
                Err(e) if e == "WEBVIEW2_MISSING" => harbor_control_center::run_visual(Some(r)),
                other => other,
            }
        }
        [a] if a == "--version" => write_stdout_line(&format!("HarborDesk Dock {VERSION}")),
        [flag] if flag == "--build-info" => write_stdout_line(
            &serde_json::to_string(harbor_studio::build_info()).map_err(|error| error.to_string())?,
        ),
        [a] if a == "--support-scope" => support::print_support_scope(VERSION),
        [a, uri] if a == "--login-callback" || a == "--callback" => {
            let raw = uri
                .to_str()
                .ok_or_else(|| "callback URI is not valid UTF-8".to_string())?;
            callback_handoff::handle_login_callback(raw, None)
        }
        [a, uri, w, title]
            if (a == "--login-callback" || a == "--callback") && w == "--window" =>
        {
            let raw = uri
                .to_str()
                .ok_or_else(|| "callback URI is not valid UTF-8".to_string())?;
            let target = title
                .to_str()
                .ok_or_else(|| "callback target window title is not valid UTF-8".to_string())?;
            callback_handoff::handle_login_callback(raw, Some(target))
        }
        [a] if a == "--self-check" => window::run(window::Run::Check),
        [a, p] if a == "--gpu-frames" => window::run(window::Run::GpuFrames(Path::new(p))),
        [a, p] if a == "--capture" => capture::capture(Path::new(p)),
        [a, p] if a == "--motion" => capture::motion(Path::new(p)),
        [a, p] if a == "--window-shot" => window::run(window::Run::Shot(Path::new(p))),
        [a, p, pose, mode, dpi] if a == "--snapshot" => {
            let pose = match pose.to_str() {
                Some("rest") => scene::Pose::Rest,
                Some("hover") => scene::Pose::Hover,
                Some("return") => scene::Pose::Return,
                _ => return Err(USAGE.into()),
            };
            let mode = parse_mode(mode).ok_or(USAGE)?;
            let dpi = dpi
                .to_str()
                .and_then(|x| x.parse::<u32>().ok())
                .filter(|d| (48..=384).contains(d))
                .ok_or(USAGE)?;
            let pixels = render::Renderer::new()?.frame(
                &scene::recording(pose),
                dpi,
                mode,
                render::Backdrop::Harbor,
                true,
                true,
            )?;
            capture::bmp(Path::new(p), &pixels, render::wh(dpi))
        }
        _ => Err(USAGE.into()),
    }
}
fn launch(args: &[OsString], role: &str) -> Result<(), String> {
    let requested = args.first().is_some_and(|flag| flag == "--try");
    let entry = if requested {
        match &args[1..] {
            [] => &[OsString::from("--edge-dock")][..],
            [flag] if flag == "--build-info" => &args[1..],
            _ => return Err(USAGE.into()),
        }
    } else {
        args
    };
    harbor_app_preferences::trial::initialize(requested)?;
    harbor_app_preferences::runtime_log::install_panic_hook(role);
    run(entry).inspect_err(|error| {
        harbor_app_preferences::runtime_log::error(role, format!("进程启动/运行异常：{error}"));
    })
}

fn main() {
    harbor_studio::set_app_version(VERSION);
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(feature = "content-qa")]
    if cfg!(feature = "content-qa") {
        if let Err(error) = window::qa_host::launch(&args) {
            let _ = write_stderr_line(&error);
            std::process::exit(2);
        }
        return;
    }
    let role = process_component_role(&args);
    if let Err(e) = launch(&args, &role) {
        let mut stderr = io::stderr().lock();
        let (stderr_result, detail) = report_main_error(&mut stderr, &e);
        drop(stderr);
        if should_show_gui_error(&args) {
            window::error(&detail);
        } else if let Err(io_err) = stderr_result {
            emit_debug_string(&format!("HarborDock error fallback: {e} ({io_err})"));
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;
    use std::io;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    struct FaultWriter {
        write_err: Option<fn() -> io::Error>,
        flush_err: Option<fn() -> io::Error>,
        write_calls: usize,
        flush_calls: usize,
    }
    impl FaultWriter {
        fn new(write_err: Option<fn() -> io::Error>, flush_err: Option<fn() -> io::Error>) -> Self {
            Self {
                write_err,
                flush_err,
                write_calls: 0,
                flush_calls: 0,
            }
        }
    }
    impl Write for FaultWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.write_calls += 1;
            match self.write_err {
                Some(make) => Err(make()),
                None => Ok(buf.len()),
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flush_calls += 1;
            match self.flush_err {
                Some(make) => Err(make()),
                None => Ok(()),
            }
        }
    }

    #[test]
    fn write_line_to_preserves_output_and_narrows_ignored_errors() {
        let mut buf = Vec::new();
        assert!(write_stdout_to(&mut buf, "HarborDesk Dock test").is_ok());
        assert_eq!(buf, b"HarborDesk Dock test\n");

        // Benign closed-pipe / no-console errors on write or flush are absorbed cleanly.
        for make_err in [
            (|| io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed")) as fn() -> io::Error,
            || io::Error::from_raw_os_error(232), // ERROR_NO_DATA
            || io::Error::from_raw_os_error(109), // ERROR_BROKEN_PIPE
            || io::Error::from_raw_os_error(6),   // ERROR_INVALID_HANDLE (no-console GUI launch)
        ] {
            let mut fail_write = FaultWriter::new(Some(make_err), None);
            assert!(write_stdout_to(&mut fail_write, "line").is_ok());

            let mut fail_flush = FaultWriter::new(None, Some(make_err));
            assert!(write_stdout_to(&mut fail_flush, "line").is_ok());
        }

        // Non-benign I/O errors (e.g., redirected file permission/disk full) must NOT be swallowed.
        for make_err in [
            (|| io::Error::new(io::ErrorKind::PermissionDenied, "denied")) as fn() -> io::Error,
            || io::Error::from_raw_os_error(112), // ERROR_DISK_FULL
        ] {
            let mut fail_write = FaultWriter::new(Some(make_err), None);
            let err = write_stdout_to(&mut fail_write, "line").unwrap_err();
            assert!(err.starts_with("stdout 写入失败："), "unexpected stdout err: {err}");

            let mut fail_flush = FaultWriter::new(None, Some(make_err));
            let err = write_stdout_to(&mut fail_flush, "line").unwrap_err();
            assert!(err.starts_with("stdout 写入失败："), "unexpected stdout flush err: {err}");
        }
    }

    #[test]
    fn write_stderr_to_narrows_ignored_errors_and_reports_real_failures_without_recursion() {
        let mut buf = Vec::new();
        assert!(write_stderr_to(&mut buf, "diagnostic line").is_ok());
        assert_eq!(buf, b"diagnostic line\n");

        // Benign closed-pipe / no-console errors on stderr write or flush stay compatible.
        for make_err in [
            (|| io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed")) as fn() -> io::Error,
            || io::Error::from_raw_os_error(232), // ERROR_NO_DATA
            || io::Error::from_raw_os_error(109), // ERROR_BROKEN_PIPE
            || io::Error::from_raw_os_error(6),   // ERROR_INVALID_HANDLE (no-console GUI launch)
        ] {
            let mut fail_write = FaultWriter::new(Some(make_err), None);
            assert!(write_stderr_to(&mut fail_write, "err line").is_ok());

            let mut fail_flush = FaultWriter::new(None, Some(make_err));
            assert!(write_stderr_to(&mut fail_flush, "err line").is_ok());

            let mut main_benign = FaultWriter::new(Some(make_err), None);
            let (res, detail) = report_main_error(&mut main_benign, "primary failure");
            assert!(res.is_ok());
            assert_eq!(detail, "primary failure");
            assert_eq!(main_benign.write_calls, 1);
        }

        // Non-benign stderr I/O errors (PermissionDenied, Win32 112) must remain observable
        // and report_main_error must never recurse or panic.
        for make_err in [
            (|| io::Error::new(io::ErrorKind::PermissionDenied, "denied")) as fn() -> io::Error,
            || io::Error::from_raw_os_error(112), // ERROR_DISK_FULL
        ] {
            let mut fail_write = FaultWriter::new(Some(make_err), None);
            let err = write_stderr_to(&mut fail_write, "err line").unwrap_err();
            assert!(err.starts_with("stderr 写入失败："), "unexpected stderr err: {err}");

            let mut fail_flush = FaultWriter::new(None, Some(make_err));
            let err = write_stderr_to(&mut fail_flush, "err line").unwrap_err();
            assert!(err.starts_with("stderr 写入失败："), "unexpected stderr flush err: {err}");

            let mut main_fail_write = FaultWriter::new(Some(make_err), None);
            let (res, detail) = report_main_error(&mut main_fail_write, "primary failure");
            let io_err = res.unwrap_err();
            assert!(io_err.starts_with("stderr 写入失败："));
            assert!(detail.contains("primary failure"));
            assert!(detail.contains(&io_err));
            assert_eq!(main_fail_write.write_calls, 1, "main error fallback must not recurse");

            let mut main_fail_flush = FaultWriter::new(None, Some(make_err));
            let (res, detail) = report_main_error(&mut main_fail_flush, "primary failure");
            let io_err = res.unwrap_err();
            assert!(io_err.starts_with("stderr 写入失败："));
            assert!(detail.contains("primary failure"));
            assert!(detail.contains(&io_err));
            assert_eq!(main_fail_flush.flush_calls, 1, "main error fallback must not recurse on flush");
        }
    }

    #[test]
    fn edge_dock_args_are_validated_before_treating_as_host() {
        assert_eq!(parse_edge_dock_args(&os(&[])), Ok((Edge::Bottom, None)));
        assert_eq!(
            parse_edge_dock_args(&os(&["--edge", "left", "--mode", "solid"])),
            Ok((Edge::Left, Some(Mode::Solid)))
        );
        assert!(parse_edge_dock_args(&os(&["--edge", "bogus"])).is_err());
        assert!(parse_edge_dock_args(&os(&["--mode"])).is_err());
        assert!(parse_edge_dock_args(&os(&["--unknown"])).is_err());

        assert!(is_dock_host_args(&os(&[])));
        assert!(is_dock_host_args(&os(&["--windowed"])));
        assert!(is_dock_host_args(&os(&["--startup"])));
        assert!(!is_dock_host_args(&os(&["--startup", "extra"])));
        assert!(is_dock_host_args(&os(&["--edge-dock"])));
        assert!(is_dock_host_args(&os(&["--edge-dock", "--edge", "top", "--mode", "liquid"])));
        assert!(!is_dock_host_args(&os(&["--edge-dock", "--edge", "bogus"])));
        assert!(!is_dock_host_args(&os(&["--windowed", "extra"])));
        assert!(!is_dock_host_args(&os(&["--version"])));
        assert!(!is_dock_host_args(&os(&["--build-info"])));
    }

    #[test]
    fn gui_error_dialog_matches_interactive_entries_only() {
        for interactive in [
            &[][..],
            &["--organizer"],
            &["--desktop-icons"],
            &["--taskbar"],
            &["--account"],
            &["--account", "--storage", r"C:\Temp\acct"],
            &["--weather"],
            &["--control-center"],
            &["--control-center", "--anchor=0,0,100,40"],
            &["--edge-dock", "--edge", "left", "--mode", "frosted"],
            &["--moments", r"C:\Temp\a.png"],
            &["--subtasks", "123e4567-e89b-12d3-a456-426614174000"],
            &["--todo-date", "2026-12-17"],
            &["--almanac-date", "2026-12-17"],
            &["--recurring-date", "2026-12-17"],
            &["--organizer-controlled", "s", "u", "p"],
        ] {
            assert!(
                should_show_gui_error(&os(interactive)),
                "expected GUI error dialog for {interactive:?}"
            );
        }

        for cli_only in [
            &["--version"][..],
            &["--build-info"],
            &["--support-scope"],
            &["--account-check"],
            &["--account-platform-probe"],
            &["--account", "--hidden", "--smoke-report", "a.json"],
            &["--organizer-check"],
            &["--desktop-icons-check"],
            &["--taskbar-check"],
            &["--taskbar-context"],
            &["--theme"],
            &["--theme-check"],
            &["--weather-check"],
            &["--weather-provider-check"],
            &["--edge-dock", "--edge", "bogus"],
            &["--control-center", "not-an-anchor"],
            &["--capture", r"C:\Temp\out"],
            &["--login-callback", "harbordock://login?code=1&state=2"],
            &["--music-online", "--profile", r"C:\p", "--config", r"C:\c", "--hidden"],
            &["--unknown-flag"],
        ] {
            assert!(
                !should_show_gui_error(&os(cli_only)),
                "expected headless CLI error for {cli_only:?}"
            );
        }
    }
}
