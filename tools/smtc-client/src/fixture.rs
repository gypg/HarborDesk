//! Owned, native silent-audio SMTC source used to test the external tool itself.
//! It is never substituted for a product acceptance result.
use crate::{
    json,
    native::{bounded, Apartment},
    Value,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Foundation::TypedEventHandler,
    Media::{
        Core::MediaSource, MediaPlaybackStatus, MediaPlaybackType, Playback::MediaPlayer,
        SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs as ButtonArgs,
    },
    Storage::StorageFile,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, WinRT::ISystemMediaTransportControlsInterop},
        UI::{Shell::SetCurrentProcessExplicitAppUserModelID, WindowsAndMessaging::*},
    },
};

static START: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if wp.0 & 0xffff == 5805 => {
            START.store(true, Ordering::Release);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn arg(name: &str) -> Option<String> {
    let args: Vec<_> = std::env::args().collect();
    args.windows(2).find(|a| a[0] == name).map(|a| a[1].clone())
}

fn text(hwnd: HWND, value: &str) {
    let value: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(value.as_ptr()));
    }
}

struct Source {
    player: MediaPlayer,
    controls: SystemMediaTransportControls,
    token: i64,
    _handler: TypedEventHandler<SystemMediaTransportControls, ButtonArgs>,
    media: Option<MediaSource>,
}

impl Source {
    fn open(sender: mpsc::Sender<Button>, hwnd: HWND) -> windows::core::Result<Self> {
        let player = MediaPlayer::new()?;
        player.SetAutoPlay(false)?;
        player.CommandManager()?.SetIsEnabled(false)?;
        let interop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        let handler =
            TypedEventHandler::<SystemMediaTransportControls, ButtonArgs>::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let _ = sender.send(args.Button()?);
                }
                Ok(())
            });
        let token = controls.ButtonPressed(&handler)?;
        Ok(Self {
            player,
            controls,
            token,
            _handler: handler,
            media: None,
        })
    }

    fn track(&mut self, path: &std::path::Path, title: &str) -> windows::core::Result<()> {
        self.player.Pause()?;
        let file = bounded(StorageFile::GetFileFromPathAsync(&HSTRING::from(
            path.as_os_str(),
        ))?)?;
        let media = MediaSource::CreateFromStorageFile(&file)?;
        self.player.SetSource(&media)?;
        if let Some(old) = self.media.replace(media) {
            let _ = old.Close();
        }
        let updater = self.controls.DisplayUpdater()?;
        updater.SetType(MediaPlaybackType::Music)?;
        updater.MusicProperties()?.SetTitle(&HSTRING::from(title))?;
        updater.Update()?;
        Ok(())
    }

    fn state(&self, state: MediaPlaybackStatus) -> windows::core::Result<()> {
        if state == MediaPlaybackStatus::Playing {
            self.player.Play()?;
        } else {
            self.player.Pause()?;
        }
        self.controls.SetPlaybackStatus(state)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.controls.RemoveButtonPressed(self.token);
        let _ = self.controls.SetIsEnabled(false);
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        if let Ok(updater) = self.controls.DisplayUpdater() {
            let _ = updater.ClearAll().and_then(|_| updater.Update());
        }
        let _ = self.player.Close();
        if let Some(media) = self.media.take() {
            let _ = media.Close();
        }
    }
}

fn exercise() -> windows::core::Result<()> {
    let run_id = arg("--run-id").unwrap_or_default();
    if run_id.len() != 12 || !run_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x80070057u32 as i32,
        )));
    }
    let media_dir = PathBuf::from(arg("--media-dir").unwrap_or_default());
    let decoy = std::env::args().any(|arg| arg == "--decoy");
    let source_id = format!(
        "HarborDesk.QA.Smtc{}.{}",
        if decoy { "Decoy" } else { "Fixture" },
        run_id
    );
    let source_wide: Vec<u16> = source_id.encode_utf16().chain(Some(0)).collect();
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(PCWSTR(source_wide.as_ptr()))?;
    }
    let _apartment = Apartment::open()?;
    let class = w!("HarborDesk.QA.SmtcFixture.v1");
    let (status_hwnd, title_hwnd, count_hwnd, window) = unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!("Owned SMTC silent fixture"),
            WS_OVERLAPPEDWINDOW,
            40,
            40,
            610,
            330,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let make = |kind, label, id: usize, y| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                kind,
                label,
                WS_CHILD | WS_VISIBLE,
                10,
                y,
                560,
                38,
                Some(hwnd),
                Some(HMENU(id as *mut _)),
                Some(instance.into()),
                None,
            )
        };
        make(w!("BUTTON"), w!("Play owned silent WAV"), 5805, 10)?;
        let state = make(w!("STATIC"), w!("Ready"), 5809, 55)?;
        let title = make(w!("STATIC"), w!("No selection"), 5810, 100)?;
        let count = make(w!("STATIC"), w!("0"), 5899, 145)?;
        if !std::env::args().any(|arg| arg == "--hidden") {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if std::env::args().any(|arg| arg == "--activation-probe")
            && std::env::var_os("HARBOR_SMTC_GUARD_MAP").is_some()
        {
            // The harness installs its thread-scoped veto before ResumeThread.
            // Exercise both a later ShowWindow and an explicit activation attempt.
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        (state, title, count, hwnd)
    };
    let titles: Vec<_> = ["A", "B", "C"]
        .iter()
        .map(|p| format!("HD23-{run_id}-{p}.wav"))
        .collect();
    let (tx, rx) = mpsc::channel();
    let mut source: Option<Source> = None;
    let mut index = 0;
    let mut count = 0;
    let end = Instant::now() + Duration::from_secs(180);
    let mut msg = MSG::default();
    'run: while Instant::now() < end {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if START.swap(false, Ordering::AcqRel) {
            if source.is_none() {
                source = Some(Source::open(tx.clone(), window)?);
            }
            tx.send(Button::Play).unwrap();
        }
        for button in rx.try_iter() {
            let source = source.as_mut().unwrap();
            let state = match button {
                Button::Pause => MediaPlaybackStatus::Paused,
                Button::Stop => MediaPlaybackStatus::Stopped,
                Button::Next => {
                    index = (index + 1) % 3;
                    MediaPlaybackStatus::Playing
                }
                Button::Previous => {
                    index = (index + 2) % 3;
                    MediaPlaybackStatus::Playing
                }
                Button::Play => MediaPlaybackStatus::Playing,
                _ => continue,
            };
            if count == 0 || button == Button::Next || button == Button::Previous {
                source.track(&media_dir.join(&titles[index]), &titles[index])?;
            }
            source.state(state)?;
            count += 1;
            text(title_hwnd, &titles[index]);
            let label = match state {
                MediaPlaybackStatus::Playing => "正在播放",
                MediaPlaybackStatus::Paused => "已暂停",
                _ => "已停止",
            };
            text(status_hwnd, &format!("{label}：{}", titles[index]));
            text(count_hwnd, &count.to_string());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(source);
    unsafe {
        if IsWindow(Some(window)).as_bool() {
            let _ = DestroyWindow(window);
        }
    }
    Ok(())
}

pub(crate) fn run() -> Value {
    match exercise() {
        Ok(()) => json!({"status":"ok", "fixture_closed":true}),
        Err(error) => {
            json!({"status":"error", "stage":"owned_native_fixture", "hresult":format!("0x{:08X}", error.code().0 as u32)})
        }
    }
}
