//! Calls the actual public production entry points on a private Desktop/Job.
use harbor_widget_style::{
    native::{self, runtime},
    Kind, Material,
};
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE, WM_COMMAND};

fn need(ok: bool, error: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(error.into())
    }
}
fn launch(name: &str, parent: &str) -> thread::JoinHandle<Result<(), String>> {
    let name = name.to_owned();
    let parent = parent.to_owned();
    thread::spawn(move || match name.as_str() {
        "clock" => harbor_clock_widget::run(),
        "almanac" => harbor_almanac_widget::run_date("2026-12-14"),
        "pomodoro" => harbor_pomodoro_widget::run(),
        "subtasks" => harbor_subtasks_widget::run_for(&parent),
        "series" => harbor_series_widget::run_date("2026-12-14"),
        "moments" => harbor_moments_widget::run(),
        _ => Err("unknown production consumer".into()),
    })
}
fn wait_window(
    worker: &thread::JoinHandle<Result<(), String>>,
) -> Result<runtime::Monitor, String> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let windows = runtime::monitors();
        if let Some(window) = windows.into_iter().next() {
            let window = window?;
            if window.applied.enabled && window.visible {
                return Ok(window);
            }
        }
        need(
            !worker.is_finished(),
            "production entry exited before a styled window was ready",
        )?;
        need(
            Instant::now() < until,
            "production window ready timeout (10s)",
        )?;
        thread::sleep(Duration::from_millis(5));
    }
}
fn own_handle(kind: Kind) -> Result<isize, String> {
    // monitors owns the exact process identity. Resolve this HWND from the
    // public adapter's list rather than class-name enumeration.
    runtime::owned_windows()
        .into_iter()
        .find(|(_, m)| m.identity.kind() == kind)
        .map(|(h, _)| h)
        .ok_or("production HWND identity missing".into())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("D08 production failed: {error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [name, output] = args.as_slice() else {
        return Err("usage: production-qa KIND ABSOLUTE_OUTPUT".into());
    };
    let output = PathBuf::from(output);
    need(output.is_absolute(), "output must be absolute")?;
    let kind = match name.as_str() {
        "clock" => Kind::Clock,
        "almanac" => Kind::Almanac,
        "pomodoro" => Kind::Pomodoro,
        "subtasks" => Kind::Subtasks,
        "series" => Kind::TaskSeries,
        "moments" => Kind::Moments,
        _ => return Err("unknown consumer".into()),
    };
    let profile =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("explicit QA profile missing")?);
    let todo = harbor_todo_core::Store::open(&profile.join("HarborDesk/Todo"))
        .map_err(|e| e.to_string())?;
    let parent = todo
        .create(
            harbor_todo_core::TaskFields::new("D08 original parent", "", None, None)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    let mut rounds = Vec::new();
    for round in 0..2 {
        let worker = launch(name, &parent.id);
        let ready = wait_window(&worker)?;
        let hwnd = own_handle(kind)?;
        if round == 1 {
            need(
                (
                    ready.applied.theme,
                    ready.applied.scale,
                    ready.applied.locked,
                ) == (2, 150, true),
                "public run restart did not restore common preferences",
            )?;
        }
        for index in 0..4 {
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    (native::MATERIAL_FIRST + index) as usize,
                    0,
                );
            }
            let actual = runtime::monitor(hwnd)?;
            need(
                actual.applied.appearances[actual.applied.theme].material
                    == Material::ALL[index as usize],
                "public run material menu did not reach Store",
            )?;
        }
        unsafe {
            SendMessageW(hwnd, WM_COMMAND, (runtime::THEME_FIRST + 2) as usize, 0);
            let scale = runtime::SCALES.iter().position(|&n| n == 150).unwrap();
            SendMessageW(
                hwnd,
                WM_COMMAND,
                (runtime::SCALE_FIRST + scale as u32) as usize,
                0,
            );
            if !runtime::monitor(hwnd)?.applied.locked {
                SendMessageW(hwnd, WM_COMMAND, runtime::LOCK as usize, 0);
            }
        }
        let applied = runtime::monitor(hwnd)?;
        need(
            applied.persisted.as_ref() == Some(&applied.applied),
            "public production monitor does not match Store bytes",
        )?;
        let identity = applied.identity.clone();
        rounds.push(applied);
        unsafe {
            SendMessageW(
                hwnd,
                if round == 0 {
                    native::SHUTDOWN_MESSAGE
                } else {
                    WM_CLOSE
                },
                0,
                0,
            );
        }
        let until = Instant::now() + Duration::from_secs(10);
        while !worker.is_finished() {
            need(
                Instant::now() < until,
                "production worker did not exit within original 10s limit",
            )?;
            thread::sleep(Duration::from_millis(5));
        }
        worker.join().map_err(|_| "production thread panicked")??;
        need(
            runtime::monitors().is_empty(),
            "production shutdown left a style registration",
        )?;
        need(
            harbor_widget_style::runtime::should_restore(&identity)? == (round == 0),
            "shutdown/close persisted incorrect enabled state",
        )?;
    }
    std::fs::write(
        output,
        serde_json::to_vec_pretty(&rounds).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("PASS D08 public run {name}: two starts, four material commands, scale, lock, theme, Store/Win32 monitor, shutdown, restart, close");
    Ok(())
}
