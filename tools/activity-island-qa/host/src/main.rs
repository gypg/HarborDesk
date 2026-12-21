//! Isolated executable, never a distribution entry point. `--player` uses
//! the existing real Windows Media Foundation player with explicit media.
use harbor_activity_island::{
    MusicPublisher, MusicSnapshot, MusicState, Options, Profile, SourceBinding,
};
use harbor_music_playback::{Playback, PlaybackEventKind, PlaybackStatus};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    mem::zeroed,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn value(args: &[String], name: &str) -> Result<String, String> {
    args.iter()
        .position(|s| s == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
        .ok_or_else(|| format!("missing {name}"))
}
fn out(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())
}
fn counts() -> serde_json::Value {
    let mut handles = 0;
    unsafe {
        GetProcessHandleCount(GetCurrentProcess(), &mut handles);
    }
    serde_json::json!({"handles":handles,"gdi":unsafe{GetGuiResources(GetCurrentProcess(),GR_GDIOBJECTS)},
        "user":unsafe{GetGuiResources(GetCurrentProcess(),GR_USEROBJECTS)}})
}

fn island(args: &[String]) -> Result<(), String> {
    let profile = Profile::open_in(value(args, "--profile")?)?;
    let mut options = Options::new(profile);
    if args.iter().any(|s| s == "--ticket") {
        let bytes = std::fs::read(value(args, "--ticket")?).map_err(|e| e.to_string())?;
        if bytes.len() > 1024 {
            return Err("ticket too large".into());
        }
        options.source = Some(
            SourceBinding::from_json(
                std::str::from_utf8(&bytes).map_err(|_| "invalid ticket UTF-8")?,
            )
            .map_err(|e| e.to_string())?,
        );
    }
    if args.iter().any(|s| s == "--scale") {
        options.scale_percent = value(args, "--scale")?.parse().map_err(|_| "bad scale")?;
    }
    let cycles: usize = if args.iter().any(|s| s == "--cycles") {
        value(args, "--cycles")?.parse().map_err(|_| "bad cycles")?
    } else {
        1
    };
    if !(1..=30).contains(&cycles) {
        return Err("cycles must be 1..30".into());
    }
    let mut samples = Vec::new();
    for index in 0..cycles {
        harbor_activity_island::run_with(options.clone())?;
        samples.push(counts());
        if args.iter().any(|s| s == "--cycle-records") {
            let directory = PathBuf::from(value(args, "--cycle-records")?);
            out(
                &directory.join(format!("cycle-{:02}.json", index + 1)),
                &serde_json::to_vec(&samples[index]).unwrap(),
            )?;
        }
    }
    if args.iter().any(|s| s == "--report") {
        out(
            Path::new(&value(args, "--report")?),
            serde_json::to_vec_pretty(
                &serde_json::json!({"schema":1,"normal_exit":true,"after_close":samples}),
            )
            .unwrap()
            .as_slice(),
        )?;
    }
    Ok(())
}

unsafe extern "system" fn player_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            for (i, text) in ["播放", "暂停/恢复", "停止", "关闭活动发布"]
                .into_iter()
                .enumerate()
            {
                if CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide(text).as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    12 + i as i32 * 132,
                    12,
                    124,
                    36,
                    hwnd,
                    7801 + i as isize,
                    GetModuleHandleW(null()),
                    null(),
                ) == 0
                {
                    return -1;
                }
            }
            0
        }
        WM_COMMAND
            if w >> 16 == BN_CLICKED as usize
                && l != 0
                && l == GetDlgItem(hwnd, (w & 0xffff) as i32) =>
        {
            PostMessageW(hwnd, WM_APP + 10, w & 0xffff, 0);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

struct PlayerFixture {
    player: Playback,
    publisher: MusicPublisher,
    log: File,
    media: PathBuf,
    last_position: Option<u64>,
    title: String,
}
impl PlayerFixture {
    fn publish(&mut self, force: bool) -> Result<(), String> {
        let state = match self.player.status() {
            PlaybackStatus::Empty => MusicState::Idle,
            PlaybackStatus::Loading => MusicState::Loading,
            PlaybackStatus::Ready => MusicState::Ready,
            PlaybackStatus::Playing => MusicState::Playing,
            PlaybackStatus::Paused => MusicState::Paused,
            PlaybackStatus::Stopped => MusicState::Stopped,
            PlaybackStatus::Ended => MusicState::Ended,
            PlaybackStatus::Failed => MusicState::Failed,
        };
        let position = self.player.position_ms();
        let bucket = position.map(|ms| ms / 1000);
        if !force && self.last_position == bucket {
            return Ok(());
        }
        self.last_position = bucket;
        let active = state != MusicState::Idle;
        let snapshot = MusicSnapshot {
            version: 1,
            generation: self.player.generation(),
            state,
            title: active.then(|| self.title.clone()),
            position_ms: if active { position } else { None },
            duration_ms: None,
        };
        self.publisher
            .publish(snapshot)
            .map_err(|e| e.to_string())?;
        writeln!(
            self.log,
            "{}",
            serde_json::json!({"state":format!("{state:?}"),"position_ms":position,
            "generation":self.player.generation()})
        )
        .map_err(|e| e.to_string())?;
        self.log.flush().map_err(|e| e.to_string())?;
        Ok(())
    }
    fn timer(&self, hwnd: HWND) {
        unsafe {
            KillTimer(hwnd, 1);
            if matches!(
                self.player.status(),
                PlaybackStatus::Loading | PlaybackStatus::Playing
            ) {
                SetTimer(hwnd, 1, 80, None);
            }
        }
    }
}

fn player(args: &[String]) -> Result<(), String> {
    let profile = Profile::open_in(value(args, "--profile")?)?;
    let publisher = MusicPublisher::new(&profile).map_err(|e| e.to_string())?;
    let ticket = publisher.binding().to_json();
    let log = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(value(args, "--log")?)
        .map_err(|e| e.to_string())?;
    let mut fixture = PlayerFixture {
        player: Playback::new().map_err(|e| e.to_string())?,
        publisher,
        log,
        media: PathBuf::from(value(args, "--media")?),
        last_position: None,
        title: if args.iter().any(|s| s == "--title") {
            value(args, "--title")?
        } else {
            "QA 合成静音 WAV".into()
        },
    };
    let module = unsafe { GetModuleHandleW(null()) };
    let name = wide("HarborDesk.ActivityIsland.QAPlayer.v1");
    let class = WNDCLASSW {
        lpfnWndProc: Some(player_proc),
        hInstance: module,
        lpszClassName: name.as_ptr(),
        hCursor: unsafe { LoadCursorW(0, IDC_ARROW) },
        hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err("player fixture class failed".into());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            name.as_ptr(),
            wide("Activity Island · real local playback fixture").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            100,
            440,
            565,
            120,
            0,
            0,
            module,
            null(),
        )
    };
    if hwnd == 0 {
        return Err("player fixture create failed".into());
    }
    let result = (|| {
        fixture.publish(true)?;
        out(Path::new(&value(args, "--ticket-out")?), ticket.as_bytes())?;
        unsafe {
            ShowWindow(
                hwnd,
                if args.iter().any(|s| s == "--activate-fixture") {
                    SW_SHOWNORMAL
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
            if args.iter().any(|s| s == "--activate-fixture") {
                SetFocus(GetDlgItem(hwnd, 7801));
            }
        }
        let mut msg: MSG = unsafe { zeroed() };
        loop {
            let status = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
            if status < 0 {
                return Err("player fixture GetMessage failed".into());
            }
            if status == 0 {
                break;
            }
            if msg.hwnd == hwnd && msg.message == WM_APP + 10 {
                match msg.wParam {
                    7801 => {
                        fixture
                            .player
                            .open(&fixture.media)
                            .map_err(|e| e.to_string())?;
                        fixture.publish(true)?;
                    }
                    7802 => {
                        match fixture.player.status() {
                            PlaybackStatus::Playing => fixture.player.pause(),
                            PlaybackStatus::Paused => fixture.player.resume(),
                            _ => Ok(()),
                        }
                        .map_err(|e| e.to_string())?;
                        fixture.publish(true)?;
                    }
                    7803 => {
                        fixture.player.close();
                        fixture.publish(true)?;
                    }
                    7804 => {
                        fixture.publisher.close().map_err(|e| e.to_string())?;
                    }
                    _ => {}
                }
                fixture.timer(hwnd);
            } else if msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam == 1 {
                let event = fixture.player.poll().map_err(|e| e.to_string())?;
                let changed = event.is_some();
                if event.is_some_and(|e| matches!(e.kind, PlaybackEventKind::Ready)) {
                    fixture.player.play().map_err(|e| e.to_string())?;
                }
                fixture.publish(changed)?;
                fixture.timer(hwnd);
            } else {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    })();
    unsafe {
        KillTimer(hwnd, 1);
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        UnregisterClassW(name.as_ptr(), module);
    }
    fixture.player.close();
    result
}

fn main() {
    // This changes only this host thread's awareness, not the monitor/system.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = if args.iter().any(|s| s == "--self-check") {
        harbor_activity_island::self_check()
    } else if args.iter().any(|s| s == "--island") {
        island(&args)
    } else if args.iter().any(|s| s == "--player") {
        player(&args)
    } else {
        Err("use --island --profile DIR [--ticket FILE] [--scale 75..200] [--cycles N --report FILE], or --player --profile DIR --media WAV --ticket-out FILE --log FILE, or --self-check".into())
    };
    if let Err(error) = result {
        eprintln!("FAIL activity-island host: {error}");
        std::process::exit(2);
    }
}
