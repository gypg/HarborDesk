//! Real public Todo entry points, same D08 identity in UI/Store/monitor.
use harbor_widget_style::{
    native::{self, runtime},
    runtime::Identity,
    Kind, Material,
};
use std::{
    path::{Path, PathBuf},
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
fn launch(mode: &str) -> thread::JoinHandle<Result<(), String>> {
    let mode = mode.to_owned();
    thread::spawn(move || {
        super::prepare_private_thread()?;
        match mode.as_str() {
            "all" => harbor_todo_widget::run_all(),
            "today" => harbor_todo_widget::run_today(),
            "date" => harbor_todo_widget::run_date("2026-12-14"),
            _ => Err("unknown Todo consumer".into()),
        }
    })
}
fn ready(worker: &thread::JoinHandle<Result<(), String>>, kind: Kind) -> Result<isize, String> {
    let until = Instant::now() + Duration::from_secs(7);
    loop {
        if let Some((hwnd, _)) = runtime::owned_windows()
            .into_iter()
            .find(|(_, m)| m.identity.kind() == kind && m.visible)
        {
            return Ok(hwnd);
        }
        need(
            !worker.is_finished(),
            "Todo public run exited before adapter registration",
        )?;
        need(Instant::now() < until, "Todo public run ready timeout (7s)")?;
        thread::sleep(Duration::from_millis(5));
    }
}
fn join(worker: thread::JoinHandle<Result<(), String>>) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(7);
    while !worker.is_finished() {
        need(
            Instant::now() < until,
            "Todo public run natural shutdown timeout (7s)",
        )?;
        thread::sleep(Duration::from_millis(5));
    }
    worker.join().map_err(|_| "Todo public thread panicked")?
}
pub fn run(root: &Path, mode: &str, output: &PathBuf) -> Result<(), String> {
    need(output.is_absolute(), "absolute evidence file required")?;
    let (kind, key) = match mode {
        "all" => (Kind::TodoAll, "all"),
        "today" => (Kind::TodoToday, "today"),
        "date" => (Kind::TodoDate, "date-2026-12-14"),
        _ => return Err("all/today/date required".into()),
    };
    let identity = Identity::new(&root.join("HarborDesk/Todo"), kind, key)?;
    let mut evidence = vec![];
    for round in 0..2 {
        let worker = launch(mode);
        let hwnd = ready(&worker, kind)?;
        let initial = runtime::monitor(hwnd)?;
        need(
            initial.identity == identity,
            "Todo UI/monitor exact identity differs",
        )?;
        if round == 1 {
            need(
                (
                    initial.applied.theme,
                    initial.applied.scale,
                    initial.applied.locked,
                ) == (2, 150, true),
                "Todo public restart did not restore theme/scale/lock",
            )?;
        }
        let mut materials = vec![];
        for i in 0..4 {
            unsafe {
                SendMessageW(hwnd, WM_COMMAND, (native::MATERIAL_FIRST + i) as usize, 0);
            }
            let m = runtime::monitor(hwnd)?;
            need(
                m.applied.appearances[m.applied.theme].material == Material::ALL[i as usize],
                "Todo real material command did not reach applied preferences",
            )?;
            need(
                m.persisted.as_ref() == Some(&m.applied),
                "Todo material Store readback mismatch",
            )?;
            materials.push(m);
        }
        let mut themes = vec![];
        need(
            initial.applied.appearances.len() == 3,
            "Todo must have three independent theme slots",
        )?;
        for theme in 0..3 {
            unsafe {
                SendMessageW(hwnd, WM_COMMAND, (runtime::THEME_FIRST + theme) as usize, 0);
            }
            let selected = runtime::monitor(hwnd)?;
            need(
                selected.applied.theme == theme as usize
                    && selected.persisted.as_ref() == Some(&selected.applied),
                "Todo theme command did not persist the selected slot",
            )?;
            themes.push(selected);
        }
        unsafe {
            let scale = runtime::SCALES
                .iter()
                .position(|&n| n == 150)
                .ok_or("150 scale absent")?;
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
        let m = runtime::monitor(hwnd)?;
        need(
            m.identity == identity && m.persisted.as_ref() == Some(&m.applied),
            "Todo final monitor and persisted identity/state differ",
        )?;
        need(
            (m.applied.theme, m.applied.scale, m.applied.locked) == (2, 150, true),
            "Todo final theme/scale/lock mismatch",
        )?;
        if round == 0 {
            need(
                initial.bounds != m.bounds,
                "Todo scale did not change real bounds",
            )?;
        }
        evidence.push(
            serde_json::json!({"initial":initial,"materials":materials,"themes":themes,"final":m}),
        );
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
        join(worker)?;
        need(
            runtime::owned_windows().is_empty(),
            "Todo closed window left style registration",
        )?;
        need(
            harbor_widget_style::runtime::should_restore(&identity)? == (round == 0),
            "Todo shutdown/close saved wrong restore state",
        )?;
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    f.write_all(&serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    println!("PASS Todo {mode}: public run x2, four materials, three theme slots, scale, lock, exact UI/Store/monitor, restart, close");
    Ok(())
}
