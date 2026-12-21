use harbor_todo_core::{Store, TaskFields};
use std::path::PathBuf;
mod style;

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().ok_or("mode required")?;
    let root = PathBuf::from(
        args.next()
            .ok_or("explicit private LOCALAPPDATA root required")?,
    );
    if !root.is_absolute() {
        return Err("absolute profile required".into());
    }
    // This process owns its environment. No machine/user registry is changed.
    std::env::set_var("LOCALAPPDATA", &root);
    if matches!(
        mode.as_str(),
        "todo" | "today" | "date" | "calendar" | "island" | "checks"
    ) {
        prepare_private_thread()?;
    }
    let todo = root.join("HarborDesk/Todo");
    match mode.as_str() {
        "seed" => {
            let delay = args
                .next()
                .unwrap_or("2500".into())
                .parse::<i64>()
                .map_err(|e| e.to_string())?;
            let s = Store::open(todo).map_err(|e| e.to_string())?;
            let t = s
                .create(
                    TaskFields::new(
                        "D09 原生同一任务",
                        "可靠投递生产路径",
                        Some(local_today()?),
                        Some(harbor_task_series::reminders::utc_now_ms() + delay),
                    )
                    .unwrap(),
                )
                .map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string(&t).unwrap());
            Ok(())
        }
        "todo" => harbor_todo_widget::run_all(),
        "today" => harbor_todo_widget::run_today(),
        "date" => harbor_todo_widget::run_date(&args.next().ok_or("date required")?),
        "calendar" => harbor_calendar_widget::run(),
        "island" => {
            let profile =
                harbor_activity_island::Profile::open_in(root.join("HarborDesk/ActivityIsland"))?;
            let mut options = harbor_activity_island::Options::new(profile.clone());
            options.discover_music = true;
            options.reminders = Some(harbor_activity_island::reminders::Binding::new(
                &profile, todo, "tasks",
            )?);
            harbor_activity_island::run_with(options)
        }
        "background" => {
            let worker = harbor_task_series::reminders::Background::start(todo);
            // An explicit finite lifecycle for the QA carrier; the production
            // guard is held by the Dock/application owner until its own shutdown.
            let seconds = args
                .next()
                .ok_or("lifecycle seconds required")?
                .parse::<u64>()
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            println!("BACKGROUND {:?}", worker.status());
            Ok(())
        }
        "pump" => {
            let b = harbor_task_series::reminders::pump(
                &todo,
                harbor_task_series::reminders::utc_now_ms(),
            )
            .map_err(|e| e.to_string())?;
            println!("claimed {}", b.items.len());
            Ok(())
        }
        "complete" => {
            let s = Store::open(todo).map_err(|e| e.to_string())?;
            let id = args.next().ok_or("task id required")?;
            let t = s.get(&id).map_err(|e| e.to_string())?;
            s.set_completed(&id, t.revision, true)
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        "inspect" => {
            let s = Store::open(todo).map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::json!({"tasks":s.list(harbor_todo_core::Query::All).map_err(|e|e.to_string())?,"deliveries":s.deliveries().map_err(|e|e.to_string())?})
            );
            Ok(())
        }
        "rollback-export" => {
            let s = Store::open(todo).map_err(|e| e.to_string())?;
            let output = PathBuf::from(args.next().ok_or("export path required")?);
            if !output.is_absolute() {
                return Err("absolute output required".into());
            }
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
                .map_err(|e| e.to_string())?;
            f.write_all(&s.legacy_snapshot().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            Ok(())
        }
        "lease-without-ack" => {
            let a = harbor_task_series::reminders::lease(
                &todo,
                "tasks",
                harbor_task_series::reminders::utc_now_ms(),
            )
            .map_err(|e| e.to_string())?
            .ok_or("no due delivery")?;
            println!("LEASE {}", serde_json::json!({"key":a.key,"token":a.token}));
            Ok(())
        }
        "checks" => {
            harbor_todo_widget::self_check()?;
            harbor_calendar_widget::self_check()?;
            harbor_calendar_widget::calendar48_check()?;
            harbor_activity_island::self_check()?;
            println!("PASS original todo/calendar/calendar48/island assertions");
            Ok(())
        }
        "style" => style::run(
            &root,
            &args.next().ok_or("all/today/date required")?,
            &PathBuf::from(args.next().ok_or("new absolute evidence file required")?),
        ),
        "music" => music(
            &root,
            &args.next().ok_or("explicit generated WAV required")?.into(),
            &PathBuf::from(args.next().ok_or("private stop-file required")?),
        ),
        _ => Err("unknown mode".into()),
    }
}

fn local_today() -> Result<harbor_todo_core::CivilDate, String> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(value: *mut SYSTEMTIME);
    }
    let mut value: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut value) };
    harbor_todo_core::CivilDate::new(value.wYear, value.wMonth as u8, value.wDay as u8)
        .map_err(|error| error.to_string())
}

fn prepare_private_thread() -> Result<(), String> {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let expected = std::env::var("HARBOR_ALMANAC_QA_DESKTOP")
        .map_err(|_| "private desktop registration required")?;
    let suffix = expected
        .strip_prefix("HarborAlmanacQA-")
        .ok_or("invalid private desktop prefix")?;
    if suffix.len() != 32 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid private desktop identity".into());
    }
    unsafe fn name(handle: isize) -> Result<String, String> {
        let mut text = [0u16; 256];
        let mut used = 0;
        if GetUserObjectInformationW(handle, UOI_NAME, text.as_mut_ptr().cast(), 512, &mut used)
            == 0
        {
            return Err("private desktop name unavailable".into());
        }
        Ok(String::from_utf16_lossy(
            &text[..text.iter().position(|v| *v == 0).unwrap_or(text.len())],
        ))
    }
    unsafe {
        let thread = GetCurrentThreadId();
        let actual = name(GetThreadDesktop(thread))?;
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input == 0 {
            return Err("input desktop identity unavailable".into());
        }
        let input_name = name(input);
        CloseDesktop(input);
        if actual != expected || input_name? == actual {
            return Err("QA thread is not on registered never-input desktop".into());
        }
        // Only this verified carrier thread, before its first native control.
        #[link(name = "imm32")]
        extern "system" {
            fn ImmDisableIME(thread: u32) -> i32;
        }
        if ImmDisableIME(thread) == 0 {
            return Err("private QA thread IME isolation failed".into());
        }
    }
    Ok(())
}

fn music(root: &std::path::Path, wave: &PathBuf, stop: &PathBuf) -> Result<(), String> {
    use harbor_activity_island::{
        MusicPublisher, MusicRegistration, MusicSnapshot, MusicState, Profile,
    };
    use harbor_music_playback::{Playback, PlaybackStatus};
    let profile = Profile::open_in(root.join("HarborDesk/ActivityIsland"))?;
    let mut publisher = MusicPublisher::new(&profile).map_err(|e| e.to_string())?;
    let _registration =
        MusicRegistration::new(&profile, &publisher.binding()).map_err(|e| e.to_string())?;
    let mut player = Playback::new().map_err(|e| e.to_string())?;
    player.open(wave).map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(7);
    while player.status() == PlaybackStatus::Loading {
        player.poll().map_err(|e| e.to_string())?;
        if std::time::Instant::now() > deadline {
            return Err("real Windows player ready timeout".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    player.play().map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(55);
    let mut last = None;
    while !stop.exists() {
        player.poll().map_err(|e| e.to_string())?;
        let state = match player.status() {
            PlaybackStatus::Playing => MusicState::Playing,
            PlaybackStatus::Ended => MusicState::Ended,
            PlaybackStatus::Ready => MusicState::Ready,
            PlaybackStatus::Paused => MusicState::Paused,
            PlaybackStatus::Stopped => MusicState::Stopped,
            PlaybackStatus::Loading => MusicState::Loading,
            PlaybackStatus::Failed => MusicState::Failed,
            PlaybackStatus::Empty => MusicState::Idle,
        };
        if last != Some(state) {
            let p = player.progress().ok();
            publisher
                .publish(MusicSnapshot {
                    version: 1,
                    generation: player.generation(),
                    state,
                    title: Some("D09 Windows 真播放器".into()),
                    position_ms: p.map(|v| v.position.as_millis() as u64),
                    duration_ms: p.and_then(|v| v.duration).map(|v| v.as_millis() as u64),
                })
                .map_err(|e| e.to_string())?;
            println!("PLAYER {state:?}");
            last = Some(state);
        }
        if std::time::Instant::now() > deadline {
            return Err("owned music stop timeout".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    player.stop().map_err(|e| e.to_string())?;
    publisher.close().map_err(|e| e.to_string())?;
    Ok(())
}
