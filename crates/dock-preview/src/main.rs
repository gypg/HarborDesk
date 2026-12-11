#![cfg_attr(windows, windows_subsystem = "windows")]
mod actions;
mod capture;
mod chrome;
mod edge;
mod foreground;
mod frame_clock;
mod launcher;
mod live;
mod music_import;
mod pin_art;
mod render;
mod scene;
mod telemetry;
mod window;
use harbor_dock_optics::Mode;
use std::{ffi::OsString, path::Path};
const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str = concat!(
    "HarborDock [--version | --edge-dock | --windowed | --launcher | --clock | --clock-check | ",
    "--calendar | --calendar-check | --countdown-days | --countdown-days-check | ",
    "--todo | --todo-today | --todo-date YYYY-MM-DD | --todo-check | ",
    "--subtasks 父待办UUID | --subtasks-check | ",
    "--almanac | --almanac-date YYYY-MM-DD | --almanac-check | ",
    "--moments [本地媒体路径 ...] | --moments-check | ",
    "--music | --music-add 本地音频路径 ... | --music-check | ",
    "--wallpaper | --wallpaper-check | --performance | --performance-check | ",
    "--updates | --updates-check | ",
    "--edge-documents | --edge-documents-check | ",
    "--recurring | --recurring-date YYYY-MM-DD | --recurring-check | ",
    "--pomodoro | --pomodoro-check | --weather | --weather-check | --weather-provider-check | ",
    "--self-check | --display-check | --tray-frames 新目录 | --tray-display-frames 新目录 | ",
    "--pin-drop-check 新目录 | --control-center | --gpu-frames 新目录 | --capture 新目录 | ",
    "--motion 新目录 | --window-shot 新文件.bmp | ",
    "--snapshot 新文件.bmp rest/hover/return transparent/frosted/liquid DPI]"
);
fn run(args: &[OsString]) -> Result<(), String> {
    match args {
        [] => window::run(window::Run::Interactive),
        [a] if a == "--launcher" => launcher::run(),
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
            println!("PASS isolated Shell document controls, separate Recent/Frequent lists and explicit open");
            Ok(())
        }
        [a] if a == "--music" => harbor_music_panel::run(),
        [a] if a == "--performance" => harbor_performance_panel::run(),
        [a] if a == "--updates" => harbor_update_panel::run(VERSION),
        [a] if a == "--updates-check" => {
            harbor_update_panel::self_check()?;
            println!("PASS hidden update panel: explicit check, version offers, failure recovery and close");
            Ok(())
        }
        [a] if a == "--performance-check" => {
            harbor_performance_panel::self_check()?;
            println!("PASS hidden performance panel: system CPU and physical memory, pause and resume sampling");
            Ok(())
        }
        [a] if a == "--wallpaper" => harbor_wallpaper_panel::run(),
        [a] if a == "--wallpaper-check" => {
            harbor_wallpaper_panel::self_check()?;
            println!("PASS isolated static wallpaper preview and restore with native controls and an injected backend");
            Ok(())
        }
        [a] if a == "--music-check" => {
            harbor_music_panel::self_check()?;
            println!("PASS isolated local music queue and native controls");
            Ok(())
        }
        [a, files @ ..] if a == "--music-add" => music_import::run(files),
        [a] if a == "--edge-dock" => window::run(window::Run::EdgeDock),
        [a] if a == "--windowed" => window::run(window::Run::Windowed),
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
            println!("PASS parent-scoped subtask checklist and native controls");
            Ok(())
        }
        [a] if a == "--almanac" => harbor_almanac_widget::run(),
        [a] if a == "--recurring" => harbor_series_widget::run(),
        [a, date] if a == "--recurring-date" => {
            harbor_series_widget::run_date(date.to_str().ok_or("重复待办日期须为 YYYY-MM-DD")?)
        }
        [a] if a == "--recurring-check" => {
            harbor_series_widget::self_check()?;
            println!("PASS recurring task rule editor, date projections and native controls");
            Ok(())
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
            println!("PASS local moments library and native playback window checks");
            Ok(())
        }
        [a, day] if a == "--almanac-date" => {
            harbor_almanac_widget::run_date(day.to_str().ok_or("黄历日期必须是 YYYY-MM-DD 文本")?)
        }
        [a] if a == "--almanac-check" => {
            harbor_almanac_widget::self_check()?;
            println!("PASS offline almanac rules, date bounds and native controls");
            Ok(())
        }
        [a, day] if a == "--todo-date" => {
            harbor_todo_widget::run_date(day.to_str().ok_or("日期必须是 YYYY-MM-DD 文本")?)
        }
        [a] if a == "--todo-check" => {
            harbor_todo_widget::self_check()?;
            println!("PASS shared task rules, native views and reminder claims");
            Ok(())
        }
        [a] if a == "--pomodoro-check" => {
            harbor_pomodoro_widget::self_check()?;
            println!("PASS pomodoro rules and hidden native controls");
            Ok(())
        }
        [a] if a == "--countdown-days-check" => {
            harbor_countdown_days::self_check()?;
            println!("PASS countdown-days rules, storage and hidden native controls");
            Ok(())
        }
        [a] if a == "--calendar-check" => {
            harbor_calendar_widget::self_check()?;
            println!("PASS calendar rules and hidden native controls");
            Ok(())
        }
        [a] if a == "--clock-check" => {
            harbor_clock_widget::self_check()?;
            println!("PASS clock rules, native controls and in-window expiry");
            Ok(())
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
            println!("weather-provider-check ok: Beijing 39.90420,116.40740; temperature={:.1}C; humidity={}%", now.temperature_c, now.humidity_pct);
            Ok(())
        }
        [a] if a == "--weather-check" => {
            harbor_weather_panel::self_check()?;
            println!("PASS weather offline and hidden-window checks");
            Ok(())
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
        [a] if a == "--version" => {
            println!("HarborDesk Dock {VERSION}");
            Ok(())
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
            let mode = match mode.to_str() {
                Some("transparent") => Mode::Transparent,
                Some("frosted") => Mode::Frosted,
                Some("liquid") => Mode::Liquid,
                _ => return Err(USAGE.into()),
            };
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
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        if args.is_empty()
            || (args.len() == 1
                && matches!(
                    args[0].to_str(),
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
                            | "--performance"
                            | "--updates"
                            | "--wallpaper"
                            | "--edge-documents"
                            | "--recurring"
                            | "--launcher"
                            | "--edge-dock"
                            | "--windowed"
                    )
                ))
        {
            window::error(&e);
        }
        std::process::exit(1);
    }
}
